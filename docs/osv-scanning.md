# OSV lockfile scanning

`scripts/osv-scan.mjs` produces a dependency vulnerability report from `Cargo.lock` (crates.io)
and `desktop/pnpm-lock.yaml` (npm) using the free, keyless OSV batch API. CI runs it as a gate on every
change: a finding fails the build unless `.osv-accepted.json` waives it with a written reason. Kepler's
core makes no network call to OSV and keeps working offline.

```bash
node scripts/osv-scan.mjs                 # human report on stdout
node scripts/osv-scan.mjs --json --out osv-report.json
node scripts/osv-scan.mjs --accepted .osv-accepted.json --fail-on-vulns  # what CI runs; exit 1 on an open finding
node scripts/osv-scan.mjs --cargo Cargo.lock --pnpm desktop/pnpm-lock.yaml
```

Each finding includes the package (`ecosystem/name@version`), OSV id, aliases, summary, severity
and the advisory source URL (the first `ADVISORY` reference, an advisory page, or the OSV entry
URL). Queries are sent in batches of at most 500 without an API key. Local/workspace Cargo
packages without a crates.io source are skipped; pnpm package and snapshot keys are deduplicated.

Tests (`scripts/osv-scan.test.mjs`, run by the CI hygiene job) use fixtures and a fake transport;
they never call the real service. The real scan runs in CI. A waiver needs an advisory id (or a package for
`"id": "*"`) and a reason, and a reason that stops being true is a reason to remove the waiver.
