FROM rust:1.99-slim AS builder

WORKDIR /app

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY migrations ./migrations

RUN cargo build --release --locked -p kepler-control-plane --bin kepler-api

FROM debian:bookworm-slim

RUN apt-get update \
  && apt-get install -y --no-install-recommends ca-certificates curl \
  && rm -rf /var/lib/apt/lists/*

COPY --from=builder /app/target/release/kepler-api /usr/local/bin/kepler-api

# The server runs as its own user, never as root. The vault key lives in a volume it owns, so sealed secrets
# survive a container that is replaced.
RUN useradd --system --create-home --home-dir /var/lib/kepler --shell /usr/sbin/nologin kepler \
  && chown -R kepler:kepler /var/lib/kepler

ENV KEPLER_HOST=0.0.0.0
ENV KEPLER_PORT=8080
ENV KEPLER_VAULT_KEY_FILE=/var/lib/kepler/vault.key

USER kepler
VOLUME ["/var/lib/kepler"]

EXPOSE 8080

# Ready, not only alive: the container is unhealthy while the database does not answer.
HEALTHCHECK --interval=10s --timeout=3s --start-period=5s --retries=5 \
  CMD curl -fsS http://127.0.0.1:8080/ready || exit 1

CMD ["kepler-api"]
