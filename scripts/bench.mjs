#!/usr/bin/env node
// Start-up time and resident memory of the two server processes, median of 5 runs.
//
//   cargo build --release -p kepler-control-plane --bin kepler-api
//   DATABASE_URL=postgres://... node scripts/bench.mjs
//
// Use an empty, disposable database: the API runs its migrations on it. The interface server writes
// its state to a temporary directory, so nothing of yours is read or changed.
import { spawn } from 'node:child_process';
import { mkdtempSync, readFileSync, readdirSync, rmSync, statSync } from 'node:fs';
import { cpus, tmpdir, totalmem } from 'node:os';
import { join, resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const api = process.env.KEPLER_API_BIN ?? join(root, 'target/release/kepler-api');
const RUNS = 5;
const API_PORT = 18191;
const UI_PORT = 3991;
if (!process.env.DATABASE_URL) {
  console.error('DATABASE_URL is required (an empty, disposable PostgreSQL database).');
  process.exit(2);
}

/** Resident memory of a process and everything it started, in MiB (Linux). */
function residentMiB(pid) {
  const parents = new Map();
  for (const entry of readdirSync('/proc')) {
    if (!/^\d+$/.test(entry)) continue;
    try {
      const stat = readFileSync(`/proc/${entry}/stat`, 'utf8');
      parents.set(Number(entry), Number(stat.slice(stat.lastIndexOf(')') + 2).split(' ')[1]));
    } catch {
      // the process ended while we were listing
    }
  }
  const family = new Set([pid]);
  for (let grew = true; grew; ) {
    grew = false;
    for (const [child, parent] of parents) {
      if (!family.has(child) && family.has(parent)) {
        family.add(child);
        grew = true;
      }
    }
  }
  let kib = 0;
  for (const member of family) {
    try {
      kib += Number(/VmRSS:\s+(\d+)/.exec(readFileSync(`/proc/${member}/status`, 'utf8'))?.[1] ?? 0);
    } catch {
      // ended
    }
  }
  return kib / 1024;
}

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

async function once(command, args, options, url) {
  const started = performance.now();
  const child = spawn(command, args, { ...options, stdio: 'ignore' });
  try {
    for (;;) {
      if (child.exitCode !== null) throw new Error(`${command} exited with ${child.exitCode}`);
      if (performance.now() - started > 60_000) throw new Error(`${url} did not answer in 60 s`);
      const ok = await fetch(url).then((response) => response.ok, () => false);
      if (ok) break;
      await sleep(10);
    }
    const ready = performance.now() - started;
    await sleep(2000);
    return { ready, memory: residentMiB(child.pid) };
  } finally {
    child.kill('SIGTERM');
    await new Promise((done) => (child.exitCode !== null ? done() : child.once('exit', done)));
  }
}

async function median(label, run) {
  const runs = [];
  for (let i = 0; i < RUNS; i += 1) runs.push(await run());
  const middle = (key) => runs.map((r) => r[key]).sort((a, b) => a - b)[Math.floor(RUNS / 2)];
  console.log(`| ${label} | ${(middle('ready') / 1000).toFixed(2)} s | ${Math.round(middle('memory'))} MiB |`);
}

const scratch = mkdtempSync(join(tmpdir(), 'kepler-bench-'));
try {
  console.log(`${cpus()[0].model.trim()}, ${Math.round(totalmem() / 2 ** 30)} GB, median of ${RUNS} runs`);
  console.log(`kepler-api binary: ${(statSync(api).size / 2 ** 20).toFixed(1)} MiB`);
  console.log('| Process | Ready | Memory after 2 s |\n|---|---|---|');
  await median('Control plane (`kepler-api`, release)', () =>
    once(api, [], { env: { ...process.env, KEPLER_HOST: '127.0.0.1', KEPLER_PORT: String(API_PORT), KEPLER_ALLOW_EPHEMERAL_VAULT: '1' } }, `http://127.0.0.1:${API_PORT}/health`),
  );
  await median('Interface server (Node, development mode)', () =>
    once(
      process.execPath,
      ['node_modules/tsx/dist/cli.mjs', 'server.ts', '--host', '127.0.0.1', '--port', String(UI_PORT)],
      { cwd: join(root, 'desktop'), env: { ...process.env, AUTCIR_STATE_FILE: join(scratch, 'state.json') } },
      `http://127.0.0.1:${UI_PORT}/`,
    ),
  );
} finally {
  rmSync(scratch, { recursive: true, force: true });
}
