#!/usr/bin/env node
// Software bill of materials from the two lockfiles, as SPDX 2.3 JSON. No network, no dependency: it reuses the
// lockfile readers of osv-scan.mjs, so the list is exactly what the vulnerability scan checks.
//
//   node scripts/sbom.mjs [--cargo FILE] [--pnpm FILE] [--version X.Y.Z] > kepler-sbom.spdx.json

import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { parseLockfiles } from './osv-scan.mjs';

const purlOf = (pkg) => {
  const type = pkg.ecosystem === 'crates.io' ? 'cargo' : 'npm';
  // A scoped npm name keeps its @, encoded as %40, as the purl specification asks.
  const name = pkg.name.startsWith('@') ? `%40${pkg.name.slice(1)}` : pkg.name;
  return `pkg:${type}/${name}@${pkg.version}`;
};

export function buildSbom({ packages, version, created }) {
  const sorted = [...packages].sort((a, b) => purlOf(a).localeCompare(purlOf(b)));
  const spdxPackages = sorted.map((pkg) => ({
    SPDXID: `SPDXRef-${createHash('sha1').update(purlOf(pkg)).digest('hex').slice(0, 16)}`,
    name: pkg.name,
    versionInfo: pkg.version,
    downloadLocation: 'NOASSERTION',
    filesAnalyzed: false,
    licenseConcluded: 'NOASSERTION',
    licenseDeclared: 'NOASSERTION',
    copyrightText: 'NOASSERTION',
    externalRefs: [{ referenceCategory: 'PACKAGE-MANAGER', referenceType: 'purl', referenceLocator: purlOf(pkg) }],
  }));
  return {
    spdxVersion: 'SPDX-2.3',
    dataLicense: 'CC0-1.0',
    SPDXID: 'SPDXRef-DOCUMENT',
    name: `kepler-${version}`,
    documentNamespace: `https://spdx.org/spdxdocs/kepler-${version}-${createHash('sha256').update(spdxPackages.map((p) => p.SPDXID).join()).digest('hex').slice(0, 32)}`,
    creationInfo: { created, creators: ['Tool: kepler-scripts-sbom'] },
    packages: spdxPackages,
  };
}

export function main(argv = process.argv.slice(2)) {
  const opt = { cargo: 'Cargo.lock', pnpm: 'desktop/pnpm-lock.yaml', version: JSON.parse(readFileSync('package.json', 'utf8')).version };
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--cargo') opt.cargo = argv[++i];
    else if (argv[i] === '--pnpm') opt.pnpm = argv[++i];
    else if (argv[i] === '--version') opt.version = argv[++i];
  }
  const { packages } = parseLockfiles({ cargoPath: opt.cargo, pnpmPath: opt.pnpm });
  if (packages.length === 0) throw new Error('No packages read from the lockfiles.');
  process.stdout.write(`${JSON.stringify(buildSbom({ packages, version: opt.version, created: new Date().toISOString() }), null, 1)}\n`);
}

if (process.argv[1] && import.meta.url === new URL(`file://${process.argv[1]}`).href) main();
