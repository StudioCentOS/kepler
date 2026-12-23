# 0025: Cloud section in the Kepler sidebar

- **Status:** Accepted, changed by [0031](0031-kepler-plugins.md): Cloud is a plugin and has no fixed line in the sidebar
- **Date:** 2026-12-18

## Context

The user wants Kepler to be the single interface to run the software house
end to end. The shared design (grilling rounds Q1-Q18) settled: a new
top-level sidebar group `Cloud` with entries Overview, OVH, GCP, Deploys,
Billing; resources scoped to the organization with optional `project_id`;
credentials per organization in Kepler's vault with env fallback; first
delivery is read-only OVH status and configuration only; Glaude keeps its
private repo and its API acts as a bridge until Kepler covers every cloud
entry.

## Decision

Kepler owns the cloud surface: a new `cloud` module in `crates/control-plane`
with endpoints `GET /api/v1/cloud/ovh/status` and `GET /api/v1/cloud/ovh/config`,
authenticated with the existing bearer session, open to every authenticated
organization member (viewers read-only via the existing middleware), and
documented in `contracts/openapi.json` through utoipa. The desktop client gets
a `Cloud` sidebar group between `workspace` and `backoffice` plus `CloudView`.

The first slice returns only host-level OVH information (OS, hostname, kernel,
uptime, IP, RAM, disk, CPU, architecture, active services) and OVH configuration
from `OVH_*` environment variables with safe defaults. No passwords, tokens, or
secrets are returned. No database tables yet: organization-scoped cloud
resources, credentials, GCP, Deploys and Billing follow in later slices.

## Consequences

- `crates/control-plane/src/cloud.rs`: new module, registered in
  `crates/control-plane/src/api/mod.rs` and `crates/control-plane/src/lib.rs`.
- OpenAPI tag `cloud` added to `contracts/openapi.json` via `make contract`.
- Sidebar `LeftNavGroupKey` gains `cloud`; `CloudView.tsx` renders Overview and
  OVH; GCP, Deploys and Billing are explicitly "coming soon" entries.
- No new dependency: standard library commands read the local host state,
  exactly like the existing read-only OVH routes in Glaude.
- Kepler stays public and Apache-2.0; no secrets, host names or client names
  are committed. Glaude stays private.
