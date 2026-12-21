# External provider registry

Kepler keeps one data manifest for external APIs in
[`config/external-providers.json`](../config/external-providers.json). It is a registry and a
periodic check, not an integration layer: no API calls are made by the application on its own
beyond re-reading a provider's terms page.

## Manifest fields

Each entry describes one provider:

| Field | Meaning |
|---|---|
| `id` | Stable lowercase identifier. |
| `baseUrl` | Public API base URL (`https://`). |
| `auth` | How the provider authenticates, or that this fact is not verified. |
| `commercialUse` | `yes`, `restricted`, `no` or `unknown`. |
| `rateLimits` | Verified quota or limit facts, including `Not verified` when absent. |
| `attribution` | Required attribution or licence notice. |
| `termsUrl` | Official terms or usage-policy page that the periodic check re-reads. |
| `fallback` | What a product uses when the provider is unavailable or forbidden. |
| `lastVerified` | Date (`YYYY-MM-DD`) a person or an agent last read the official page. |
| `ownerProduct` | Product responsible for the entry, or `unassigned`. |
| `termsDigest` | `sha256:<hex>` of the normalized terms page, or `null` when automated reads are blocked. |
| `enabledIn` | Products where the provider is enabled, each `{ "product": "...", "commercial": true/false }`. |
| `notes` | Short constraints from the verified page. |

### Commercial enable guard

A manifest is rejected when a provider is enabled in a commercial product with `commercialUse`
other than `yes`. The CLI enforces the same rule before adding a binding:

```bash
node scripts/provider-registry.mjs enable open-meteo-free --product "Some Product" --commercial
# exits 1: refusing to enable open-meteo-free ... commercialUse is no
```

`restricted` and `unknown` stay blocked for commercial products until a person verifies the terms
and updates the manifest facts and date.

## Commands

```bash
node scripts/provider-registry.mjs validate
node scripts/provider-registry.mjs check --today 2026-12-18
node scripts/provider-registry.mjs check --today 2026-12-18 --strict --json
node scripts/provider-registry.mjs snapshot --write --today 2026-12-18
node scripts/provider-registry.mjs enable open-charge-map --product "Some Product" --commercial
```

- `validate` checks required fields, enums, dates, URLs and commercial bindings.
- `check` fetches every `termsUrl` and computes the normalized visible-text digest. It reports:
  - `changed` when the digest differs from `termsDigest`;
  - `missing-baseline` when no digest was recorded yet;
  - `unreadable` when the terms page refuses or fails the read (for example Pexels answers 403);
  - `stale` when `lastVerified` is more than 30 days old.
  `--strict` exits 1 when there is any finding.
- `snapshot` reads the pages and prints digests; with `--write` it records them and sets
  `lastVerified` to `--today` (use it only after a person or an agent has read the terms).
- `enable` refuses a commercial binding for `commercialUse != yes`; add `--write` to update the
  manifest after the check passes.

## Periodic check

`.github/workflows/provider-registry.yml` runs `check --strict` every Monday at 06:00 UTC and on
demand. A non-empty findings report fails the run. To clear a finding, a person or an agent reads
the official terms page, updates the manifest facts (`auth`, `commercialUse`, `rateLimits`,
`attribution`, `fallback`, `ownerProduct`, `lastVerified`) and runs `snapshot --write` for the
reviewed terms page. Pexels refuses automated reads (403), so its baseline stays `null` until a
person records the reviewed digest; the `unreadable` finding is the reminder that this needs a
person.

## Initial records (verified 2026-12-18)

The nine records come from the facts verified on official provider pages:

| Provider | Commercial use | Verified fact |
|---|---|---|
| `openrouter-free` | `unknown` | `:free` 20 req/min, 50 req/day (1,000/day after 10 credits); key required; commercial use not stated. |
| `cloudflare-workers-ai` | `unknown` | 10,000 Neurons/day free, resets 00:00 UTC; commercial use not stated. |
| `nominatim` | `restricted` | Max 1 req/s, cache required, identifying User-Agent, no reselling; care needed when serving paying customers. |
| `open-charge-map` | `yes` | Data CC BY 4.0, visible attribution required, no numeric limits found. |
| `hacker-news` | `unknown` | No rate limit stated; data licence not stated; never a republishing licence. |
| `pexels` | `yes` | Existing keys 200 req/h and 20,000/month; commercial use allowed with a prominent link; new key issuance paused; automated reads return 403. |
| `open-meteo-free` | `no` | Non-commercial only, 10,000 calls/day, no uptime guarantee; commercial licence needs the customer plan or self-hosting. |
| `world-bank` | `no` | Terms forbid using the APIs to facilitate commercial uses of the Materials. |
| `overpass-public` | `no` | Commercial apps and websites are against the usage policy in pretty much all cases. |

Facts not found on the official pages stay marked `Not stated in verified facts` or `Not verified`
instead of being guessed.
