.PHONY: help api web db up down fmt lint test contract contract-check check gate build smoke clean

help:
	@printf '%s\n' \
		'Kepler development targets:' \
		'  make db             Start PostgreSQL only (Docker)' \
		'  make api            Run the Rust control plane on :8080' \
		'  make web            Run the Vite UI on :3000' \
		'  make up             Build and run the full stack (Docker)' \
		'  make down           Stop the Docker stack' \
		'  make fmt            Format Rust sources' \
		'  make lint           Clippy with warnings as errors' \
		'  make test           Rust tests' \
		'  make contract       Regenerate contracts/openapi.json' \
		'  make contract-check Fail if the contract is stale' \
		'  make check          Format, lint, test, typecheck, build' \
		'  make smoke          Run the API smoke test against a live server'

api:
	# A development instance may lose its sealed secrets; a real one sets KEPLER_ENCRYPTION_KEY or KEPLER_VAULT_KEY_FILE.
	KEPLER_ALLOW_EPHEMERAL_VAULT=1 cargo run -p kepler-control-plane --bin kepler-api

web:
	cd desktop && pnpm dev:web

db:
	docker compose up -d db

up:
	docker compose up --build

down:
	docker compose down

fmt:
	cargo fmt --all

lint:
	cargo clippy --workspace --all-targets -- -D warnings

test:
	cargo test --workspace

contract:
	cargo run -q -p kepler-control-plane --bin export-openapi > contracts/openapi.json

contract-check:
	@tmp=$$(mktemp); \
	cargo run -q -p kepler-control-plane --bin export-openapi > $$tmp; \
	if ! diff -u contracts/openapi.json $$tmp; then \
		rm -f $$tmp; \
		echo "contracts/openapi.json is stale: run 'make contract'"; \
		exit 1; \
	fi; \
	rm -f $$tmp

gate:
	./scripts/gate.sh run

check:
	cargo fmt --all --check
	cargo clippy --workspace --all-targets -- -D warnings
	cargo test --workspace
	cd desktop && pnpm typecheck
	cd desktop && pnpm build
	$(MAKE) contract-check

build:
	cargo build --release --workspace
	cd desktop && pnpm build

smoke:
	./scripts/smoke-api.sh

clean:
	cargo clean
	rm -rf desktop/out desktop/dist node_modules
