#!/usr/bin/env bash
# Backs up the Kepler database, and the vault key beside it when one is configured.
#
#   DATABASE_URL=postgres://... scripts/backup-db.sh [DIRECTORY]
#
# Writes kepler-<UTC time>.dump (pg_dump custom format) and, when KEPLER_VAULT_KEY_FILE names a file,
# kepler-<UTC time>.vault-key with mode 0600. Secrets sealed under a key that is not backed up cannot be read
# after a restore, so the two travel together. Prints the dump path last. Nothing is deleted.
set -euo pipefail

: "${DATABASE_URL:?Set DATABASE_URL to the database to back up}"
dir="${1:-./backups}"
stamp="$(date -u +%Y%m%dT%H%M%SZ)"
mkdir -p "$dir"
chmod 700 "$dir"

dump="$dir/kepler-$stamp.dump"
pg_dump --format=custom --no-owner --file="$dump" "$DATABASE_URL"
chmod 600 "$dump"
# A dump that cannot be listed is not a backup.
pg_restore --list "$dump" >/dev/null

if [[ -n "${KEPLER_VAULT_KEY_FILE:-}" && -f "$KEPLER_VAULT_KEY_FILE" ]]; then
  install -m 600 "$KEPLER_VAULT_KEY_FILE" "$dir/kepler-$stamp.vault-key"
  echo "vault key: $dir/kepler-$stamp.vault-key" >&2
else
  echo "no vault key file configured: back up KEPLER_ENCRYPTION_KEY yourself" >&2
fi
echo "$dump"
