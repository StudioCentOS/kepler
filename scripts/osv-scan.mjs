#!/usr/bin/env node
// OSV lockfile scan (free, no API key): parses Cargo.lock and pnpm-lock.yaml, queries
// https://api.osv.dev/v1/querybatch and reports vulnerabilities with their advisory source.
// The scan is an optional report job; Kepler's core makes no network call to OSV.

import { readFileSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';

export const DEFAULT_OSV_URL = 'https://api.osv.dev/v1/querybatch';
const BATCH_SIZE = 500;

export function parseCargoLock(text) {
  const packages = [];
  let current = null;
  for (const rawLine of String(text).split(/\r?\n/)) {
    const line = rawLine.trim();
    if (line === '[[package]]') {
      if (current) packages.push(current);
      current = { name: null, version: null, source: null };
      continue;
    }
    if (!current) continue;
    const name = line.match(/^name\s*=\s*"([^"]+)"/);
    if (name) current.name = name[1];
    const version = line.match(/^version\s*=\s*"([^"]+)"/);
    if (version) current.version = version[1];
    const source = line.match(/^source\s*=\s*"([^"]+)"/);
    if (source) current.source = source[1];
  }
  if (current) packages.push(current);
  return packages
    .filter((item) => item.name && item.version && item.source && item.source.includes('crates.io'))
    .map((item) => ({ ecosystem: 'crates.io', name: item.name, version: item.version }));
}

function parsePnpmKey(rawKey) {
  let key = rawKey.trim();
  if ((key.startsWith("'") && key.endsWith("'")) || (key.startsWith('"') && key.endsWith('"'))) {
    key = key.slice(1, -1);
  }
  key = key.replace(/^\//, '').replace(/\(.*$/, '');
  if (!key || key.startsWith('file:') || key.startsWith('link:')) return null;
  const at = key.lastIndexOf('@');
  if (at <= 0) return null;
  const name = key.slice(0, at);
  const version = key.slice(at + 1);
  if (!name || !version || !/^\d/.test(version)) return null;
  return { ecosystem: 'npm', name, version };
}

export function parsePnpmLock(text) {
  const seen = new Set();
  const packages = [];
  let section = '';
  for (const rawLine of String(text).split(/\r?\n/)) {
    if (/^\S/.test(rawLine)) {
      section = rawLine.trim().endsWith(':') ? rawLine.trim().slice(0, -1) : '';
      continue;
    }
    if (section !== 'packages' && section !== 'snapshots') continue;
    const keyMatch = rawLine.match(/^  ["']?([^'"]+?)["']?:\s*$/);
    if (!keyMatch) continue;
    const parsed = parsePnpmKey(keyMatch[1]);
    if (!parsed) continue;
    const id = `${parsed.name}@${parsed.version}`;
    if (seen.has(id)) continue;
    seen.add(id);
    packages.push(parsed);
  }
  return packages;
}

export function parseLockfiles({ cargoPath, pnpmPath } = {}) {
  const packages = [];
  const sources = [];
  if (cargoPath) {
    const text = readFileSync(cargoPath, 'utf8');
    const parsed = parseCargoLock(text);
    packages.push(...parsed);
    sources.push({ path: cargoPath, lockfile: 'Cargo.lock', packages: parsed.length });
  }
  if (pnpmPath) {
    const text = readFileSync(pnpmPath, 'utf8');
    const parsed = parsePnpmLock(text);
    packages.push(...parsed);
    sources.push({ path: pnpmPath, lockfile: 'pnpm-lock.yaml', packages: parsed.length });
  }
  const unique = [];
  const seen = new Set();
  for (const item of packages) {
    const key = `${item.ecosystem}/${item.name}@${item.version}`;
    if (seen.has(key)) continue;
    seen.add(key);
    unique.push(item);
  }
  return { sources, packages: unique };
}

function advisorySource(vuln) {
  const references = Array.isArray(vuln.references) ? vuln.references : [];
  const advisory = references.find((ref) => String(ref.type ?? '').toUpperCase() === 'ADVISORY' && ref.url)
    ?? references.find((ref) => ref.url && /advisory|security|github\.com\/advisories|cve|nvd/i.test(ref.url))
    ?? references.find((ref) => ref.url);
  if (advisory && advisory.url) {
    return { url: advisory.url, type: advisory.type ?? 'REFERENCE' };
  }
  return { url: `https://osv.dev/vulnerability/${vuln.id}`, type: 'OSV' };
}

function severityOf(vuln) {
  const db = vuln.database_specific ?? {};
  if (typeof db.severity === 'string' && db.severity) return db.severity;
  const cvss = Array.isArray(vuln.severity) ? vuln.severity : [];
  const score = cvss.map((item) => item.score).find(Boolean);
  return score ?? 'unknown';
}

export async function queryOsv(packages, options = {}) {
  const fetchImpl = options.fetchImpl ?? fetch;
  const url = options.osvUrl ?? DEFAULT_OSV_URL;
  const results = [];
  for (let start = 0; start < packages.length; start += BATCH_SIZE) {
    const batch = packages.slice(start, start + BATCH_SIZE);
    const response = await fetchImpl(url, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', Accept: 'application/json' },
      body: JSON.stringify({
        queries: batch.map((item) => ({
          package: { ecosystem: item.ecosystem, name: item.name },
          version: item.version,
        })),
      }),
    });
    if (!response.ok) throw new Error(`OSV answered HTTP ${response.status}`);
    const body = await response.json();
    const batchResults = Array.isArray(body.results) ? body.results : [];
    batch.forEach((pkg, index) => {
      const vulns = Array.isArray(batchResults[index]?.vulns) ? batchResults[index].vulns : [];
      for (const vuln of vulns) {
        const source = advisorySource(vuln);
        results.push({
          package: { ecosystem: pkg.ecosystem, name: pkg.name, version: pkg.version },
          id: vuln.id ?? 'unknown',
          aliases: Array.isArray(vuln.aliases) ? vuln.aliases : [],
          summary: vuln.summary ?? vuln.details ?? '',
          severity: severityOf(vuln),
          advisoryUrl: source.url,
          advisorySource: source.type,
          modified: vuln.modified ?? null,
        });
      }
    });
  }
  return results;
}

export async function scanLockfiles(options = {}) {
  const loaded = parseLockfiles({
    cargoPath: options.cargoPath === undefined ? 'Cargo.lock' : options.cargoPath,
    pnpmPath: options.pnpmPath === undefined ? 'desktop/pnpm-lock.yaml' : options.pnpmPath,
  });
  const vulnerabilities = await queryOsv(loaded.packages, options);
  const ecosystems = { crates: 0, npm: 0 };
  for (const pkg of loaded.packages) {
    if (pkg.ecosystem === 'crates.io') ecosystems.crates += 1;
    if (pkg.ecosystem === 'npm') ecosystems.npm += 1;
  }
  return {
    generatedAt: new Date().toISOString(),
    osvUrl: options.osvUrl ?? DEFAULT_OSV_URL,
    lockfiles: loaded.sources,
    totalPackages: loaded.packages.length,
    ecosystems,
    vulnerabilities,
    summary: {
      vulnerabilities: vulnerabilities.length,
      vulnerablePackages: new Set(vulnerabilities.map((item) => `${item.package.ecosystem}/${item.package.name}@${item.package.version}`)).size,
    },
  };
}

/**
 * Splits findings into those still to fix and those the project accepted on purpose. An accepted entry
 * is `{ id, package?, reason }`: it names the advisory (or an alias; `*` with a package waives every advisory of
 * that package), may narrow it to one package, and must say why, so a scan that fails always means something new.
 */
export function applyAcceptedRisks(vulnerabilities, accepted = []) {
  for (const entry of accepted) {
    if (!entry || typeof entry.id !== 'string' || typeof entry.reason !== 'string' || entry.reason.trim() === '') {
      throw new Error(`Accepted risk needs an id and a reason: ${JSON.stringify(entry)}`);
    }
  }
  const open = [];
  const waived = [];
  for (const item of vulnerabilities) {
    const hit = accepted.find(
      (entry) =>
        (entry.id === '*' ? Boolean(entry.package) : entry.id === item.id || item.aliases.includes(entry.id)) &&
        (!entry.package || entry.package === item.package.name),
    );
    if (hit) waived.push({ ...item, reason: hit.reason });
    else open.push(item);
  }
  return { open, waived };
}

function parseArgs(argv) {
  const options = {};
  const positional = [];
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--cargo') options.cargoPath = argv[++i];
    else if (arg === '--pnpm') options.pnpmPath = argv[++i];
    else if (arg === '--osv-url') options.osvUrl = argv[++i];
    else if (arg === '--out') options.out = argv[++i];
    else if (arg === '--json') options.json = true;
    else if (arg === '--accepted') options.acceptedPath = argv[++i];
    else if (arg === '--fail-on-vulns') options.failOnVulns = true;
    else if (arg === '--help' || arg === '-h') options.help = true;
    else positional.push(arg);
  }
  return { options, positional };
}

function usage() {
  return [
    'Usage: node scripts/osv-scan.mjs [--cargo FILE] [--pnpm FILE] [--json] [--out FILE] [--osv-url URL] [--accepted FILE] [--fail-on-vulns]',
    'Default inputs: Cargo.lock and desktop/pnpm-lock.yaml (OSV batch API, no key required).',
  ].join('\n');
}

export async function main(argv = process.argv.slice(2)) {
  const { options } = parseArgs(argv);
  if (options.help) {
    console.log(usage());
    return 0;
  }
  const report = await scanLockfiles({
    cargoPath: options.cargoPath,
    pnpmPath: options.pnpmPath,
    osvUrl: options.osvUrl,
  });
  const accepted = options.acceptedPath ? JSON.parse(readFileSync(options.acceptedPath, 'utf8')) : [];
  const { open, waived } = applyAcceptedRisks(report.vulnerabilities, accepted);
  report.vulnerabilities = open;
  report.accepted = waived;
  report.summary.vulnerabilities = open.length;
  report.summary.vulnerablePackages = new Set(open.map((item) => `${item.package.ecosystem}/${item.package.name}@${item.package.version}`)).size;
  if (options.out) writeFileSync(options.out, `${JSON.stringify(report, null, 2)}\n`);
  if (options.json) {
    console.log(JSON.stringify(report, null, 2));
  } else {
    for (const source of report.lockfiles) {
      console.log(`${source.lockfile}\t${source.packages} packages (${source.path})`);
    }
    console.log(`Total: ${report.totalPackages} packages (crates ${report.ecosystems.crates}, npm ${report.ecosystems.npm}); vulnerabilities: ${report.summary.vulnerabilities} in ${report.summary.vulnerablePackages} package(s)`);
    if (waived.length > 0) console.log(`Accepted on purpose: ${waived.length} (${options.acceptedPath})`);
    for (const item of report.vulnerabilities) {
      console.log(`${item.package.ecosystem}/${item.package.name}@${item.package.version}\t${item.id}\t${item.severity}\t${item.advisoryUrl}`);
    }
  }
  return options.failOnVulns && report.vulnerabilities.length > 0 ? 1 : 0;
}

if (process.argv[1] && resolve(process.argv[1]) === resolve(new URL(import.meta.url).pathname)) {
  const code = await main();
  process.exit(code);
}
