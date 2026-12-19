import assert from 'node:assert/strict';
import test from 'node:test';
import { applyAcceptedRisks, parseCargoLock, parsePnpmLock, queryOsv, scanLockfiles } from './osv-scan.mjs';

const CARGO = `version = 4
[[package]]
name = "anyhow"
version = "1.0.105"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "local-crate"
version = "0.1.0"
`;
const PNPM = `lockfileVersion: '9.0'
packages:
  '@babel/code-frame@7.29.17':
    resolution: {integrity: sha512-x}
  react@19.3.0:
    resolution: {integrity: sha512-y}
snapshots:
  '@babel/code-frame@7.29.17': {}
  react@19.3.0(peer@1.0.0): {}
`;
const fakeFetch = (requests) => async (url, init) => {
  const body = JSON.parse(init.body);
  requests.push({ url, body });
  const results = body.queries.map((query) => {
    if (query.package.name === 'anyhow') {
      return { vulns: [{
        id: 'RUSTSEC-2026-0001',
        aliases: ['CVE-2026-0001'],
        summary: 'Example advisory',
        severity: [{ type: 'CVSS_V3', score: '7.5' }],
        database_specific: { severity: 'HIGH' },
        references: [{ type: 'ADVISORY', url: 'https://rustsec.org/advisories/RUSTSEC-2026-0001' }],
      }] };
    }
    if (query.package.name === 'react') {
      return { vulns: [{
        id: 'GHSA-xxxx-yyyy-zzzz',
        summary: 'React advisory',
        references: [{ type: 'WEB', url: 'https://github.com/advisories/GHSA-xxxx-yyyy-zzzz' }],
      }] };
    }
    return {};
  });
  return new Response(JSON.stringify({ results }), { status: 200, headers: { 'content-type': 'application/json' } });
};

test('lockfiles are parsed for crates.io and npm packages without local crates', () => {
  const cargo = parseCargoLock(CARGO);
  assert.deepEqual(cargo, [{ ecosystem: 'crates.io', name: 'anyhow', version: '1.0.105' }]);
  const pnpm = parsePnpmLock(PNPM);
  assert.deepEqual(pnpm.map((item) => `${item.name}@${item.version}`), ['@babel/code-frame@7.29.17', 'react@19.3.0']);
});

test('OSV batch query reports vulnerabilities with advisory source', async () => {
  const directRequests = [];
  const vulns = await queryOsv(
    [
      { ecosystem: 'crates.io', name: 'anyhow', version: '1.0.105' },
      { ecosystem: 'npm', name: 'react', version: '19.3.0' },
    ],
    { fetchImpl: fakeFetch(directRequests), osvUrl: 'https://osv.test/v1/querybatch' },
  );
  assert.equal(directRequests.length, 1);
  assert.equal(directRequests[0].url, 'https://osv.test/v1/querybatch');
  assert.deepEqual(directRequests[0].body.queries[0], {
    package: { ecosystem: 'crates.io', name: 'anyhow' }, version: '1.0.105',
  });
  assert.equal(vulns.length, 2);
  const rust = vulns.find((item) => item.id === 'RUSTSEC-2026-0001');
  assert.equal(rust.advisoryUrl, 'https://rustsec.org/advisories/RUSTSEC-2026-0001');
  assert.equal(rust.advisorySource, 'ADVISORY');
  assert.equal(rust.severity, 'HIGH');
  assert.deepEqual(rust.aliases, ['CVE-2026-0001']);
  const react = vulns.find((item) => item.id === 'GHSA-xxxx-yyyy-zzzz');
  assert.equal(react.advisoryUrl, 'https://github.com/advisories/GHSA-xxxx-yyyy-zzzz');
  assert.equal(react.severity, 'unknown');
});

test('scanLockfiles reads both lockfiles and builds the report', async () => {
  const dir = await import('node:fs/promises').then((fs) => fs.mkdtemp('/tmp/kepler-osv-test-'));
  const { writeFileSync, rmSync } = await import('node:fs');
  const cargoPath = `${dir}/Cargo.lock`;
  const pnpmPath = `${dir}/pnpm-lock.yaml`;
  writeFileSync(cargoPath, CARGO);
  writeFileSync(pnpmPath, PNPM);
  const requests = [];
  const report = await scanLockfiles({
    cargoPath,
    pnpmPath,
    fetchImpl: fakeFetch(requests),
    osvUrl: 'https://osv.test/v1/querybatch',
  });
  rmSync(dir, { recursive: true, force: true });
  assert.equal(report.totalPackages, 3);
  assert.deepEqual(report.ecosystems, { crates: 1, npm: 2 });
  assert.equal(report.lockfiles.length, 2);
  assert.equal(report.summary.vulnerabilities, 2);
  assert.equal(report.summary.vulnerablePackages, 2);
  assert.equal(report.vulnerabilities[0].advisoryUrl.startsWith('https://'), true);
  assert.equal(requests.length, 1);
});

test('batch requests stay within 500 queries', async () => {
  const packages = Array.from({ length: 501 }, (_, index) => ({ ecosystem: 'npm', name: `pkg${index}`, version: '1.0.0' }));
  const requests = [];
  const fake = async (url, init) => {
    requests.push(JSON.parse(init.body));
    const count = JSON.parse(init.body).queries.length;
    return new Response(JSON.stringify({ results: Array.from({ length: count }, () => ({})) }), { status: 200 });
  };
  await queryOsv(packages, { fetchImpl: fake });
  assert.equal(requests.length, 2);
  assert.equal(requests[0].queries.length, 500);
  assert.equal(requests[1].queries.length, 1);
});

test('an accepted risk is waived by id or alias, and only for the package it names', () => {
  const finding = (id, name, aliases = []) => ({ id, aliases, package: { ecosystem: 'crates.io', name, version: '1.0.0' } });
  const found = [finding('RUSTSEC-1', 'rsa', ['GHSA-1']), finding('RUSTSEC-1', 'other'), finding('RUSTSEC-2', 'chrono')];
  const { open, waived } = applyAcceptedRisks(found, [{ id: 'GHSA-1', package: 'rsa', reason: 'Not compiled.' }]);
  assert.deepEqual(waived.map((item) => item.package.name), ['rsa']);
  assert.deepEqual(open.map((item) => item.package.name), ['other', 'chrono']);
});

test('an accepted risk without a reason is refused', () => {
  assert.throws(() => applyAcceptedRisks([], [{ id: 'RUSTSEC-1', reason: ' ' }]), /needs an id and a reason/);
});

test('a wildcard entry waives every advisory of one named package and nothing else', () => {
  const finding = (id, name) => ({ id, aliases: [], package: { ecosystem: 'npm', name, version: '1.0.0' } });
  const { open, waived } = applyAcceptedRisks([finding('A', 'tar'), finding('B', 'tar'), finding('C', 'vite')], [{ id: '*', package: 'tar', reason: 'Build tool.' }]);
  assert.equal(waived.length, 2);
  assert.deepEqual(open.map((item) => item.package.name), ['vite']);
  assert.equal(applyAcceptedRisks([finding('A', 'tar')], [{ id: '*', reason: 'No package named.' }]).waived.length, 0);
});
