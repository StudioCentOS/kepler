import assert from 'node:assert/strict';
import test from 'node:test';
import { buildSbom } from './sbom.mjs';

const packages = [
  { ecosystem: 'npm', name: '@babel/core', version: '7.29.0' },
  { ecosystem: 'crates.io', name: 'anyhow', version: '1.0.105' },
];

test('every package becomes an SPDX package with a package URL', () => {
  const sbom = buildSbom({ packages, version: '0.2.0', created: '2026-12-19T00:00:00Z' });
  assert.equal(sbom.spdxVersion, 'SPDX-2.3');
  assert.deepEqual(
    sbom.packages.map((p) => p.externalRefs[0].referenceLocator),
    ['pkg:cargo/anyhow@1.0.105', 'pkg:npm/%40babel/core@7.29.0'],
  );
});

test('the identifiers are stable, so two runs on one lockfile give one document', () => {
  const a = buildSbom({ packages, version: '0.2.0', created: 'x' });
  const b = buildSbom({ packages: [...packages].reverse(), version: '0.2.0', created: 'x' });
  assert.deepEqual(a.packages.map((p) => p.SPDXID), b.packages.map((p) => p.SPDXID));
  assert.equal(a.documentNamespace, b.documentNamespace);
});
