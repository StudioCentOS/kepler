#!/usr/bin/env node
// One number for the whole product. The root package.json owns it, the desktop app and the Rust
// workspace follow. A release tag has to equal v<version>, so these files can never disagree:
// a mismatch here would ship an AppImage named after a version that no tag points at.
//
//   node scripts/version.mjs            check, exit 1 when the files disagree
//   node scripts/version.mjs --set 0.2.0  write the number everywhere
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const SOURCE = 'package.json';
const FOLLOWERS = ['desktop/package.json', 'Cargo.toml'];
const LOCK = 'Cargo.lock';

const read = (file) => readFileSync(resolve(root, file), 'utf8');
const write = (file, text) => writeFileSync(resolve(root, file), text);

/** The version of a package.json, the first one under [workspace.package] for a Cargo manifest. */
function versionOf(file) {
  const text = read(file);
  if (file.endsWith('.json')) {
    const parsed = JSON.parse(text);
    if (!parsed.version) throw new Error(`${file} has no version`);
    return { current: parsed.version, set: (v) => write(file, text.replace(`"version": "${parsed.version}"`, `"version": "${v}"`)) };
  }
  const section = text.match(/\n\[workspace\.package\]\n/);
  if (!section) throw new Error(`${file} has no [workspace.package]`);
  const start = section.index + section[0].length;
  const rest = text.slice(start);
  const line = rest.match(/^version = "([^"]+)"/m);
  if (!line) throw new Error(`${file} has no version in [workspace.package]`);
  const current = line[1];
  return { current, set: (v) => write(file, text.slice(0, start) + rest.replace(`version = "${current}"`, `version = "${v}"`)) };
}

/** The crates of this workspace in the lock file: the entries that name no source. */
function lockedCrates() {
  const crates = read(LOCK)
    .split('\n[[package]]\n')
    .slice(1)
    .filter((entry) => !/^source = /m.test(entry))
    .map((entry) => ({ name: entry.match(/^name = "([^"]+)"/m)?.[1], version: entry.match(/^version = "([^"]+)"/m)?.[1] }));
  if (crates.length === 0) throw new Error(`${LOCK} names no crate of this workspace`);
  return crates;
}

const source = versionOf(SOURCE);
const argument = process.argv.slice(2);

if (argument[0] === '--set') {
  const next = argument[1];
  if (!/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(next ?? '')) {
    console.error(`not a version: ${next ?? '(nothing)'}`);
    process.exit(2);
  }
  for (const file of [SOURCE, ...FOLLOWERS]) versionOf(file).set(next);
  console.log(`version ${next} written to ${[SOURCE, ...FOLLOWERS].join(', ')}`);
  console.log(`now run: cargo update -w --offline (${LOCK})`);
  process.exit(0);
}

if (argument.length > 0) {
  console.error('usage: node scripts/version.mjs [--set <version>]');
  process.exit(2);
}

const rows = [SOURCE, ...FOLLOWERS].map((file) => ({ file, version: versionOf(file).current }));
const disagreed = rows.filter((row) => row.version !== source.current);
for (const row of rows) console.log(`${row.version.padEnd(16)} ${row.file}`);
const crates = lockedCrates();
const stale = crates.filter((crate) => crate.version !== source.current);
console.log(`${stale.length === 0 ? source.current.padEnd(16) : 'stale'.padEnd(16)} ${LOCK} (${crates.length} crates)`);
console.log(`tag: v${source.current}`);

// The Docker image builds with --locked, which stops on a lock file that is behind the manifests.
if (stale.length > 0) {
  console.error(`\n${LOCK} is behind ${SOURCE}: ${stale.map((crate) => `${crate.name} ${crate.version}`).join(', ')}. Run: cargo update -w --offline`);
  process.exitCode = 1;
}

if (disagreed.length > 0) {
  console.error(`\n${disagreed.map((row) => row.file).join(', ')} disagree with ${SOURCE}. Run: node scripts/version.mjs --set ${source.current}`);
  process.exit(1);
}
