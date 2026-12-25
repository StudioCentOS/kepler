#!/usr/bin/env node
// Fails when the built web client grows past its budget (bench/budgets.json). Run after `pnpm build`.
// Sizes are gzip level 9, which does not depend on the machine.
import { readdirSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { gzipSync } from 'node:zlib';

const root = resolve(import.meta.dirname, '..');
const assets = join(root, 'desktop/out/web/assets');
const budgets = JSON.parse(readFileSync(join(root, 'bench/budgets.json'), 'utf8')).web;
const size = (file) => gzipSync(readFileSync(join(assets, file)), { level: 9 }).length / 1024;

const files = readdirSync(assets);
// A translation is its own file, read only by who uses that language: it has a budget apart.
const languages = files.filter((file) => /^[a-z]{2}-[\w-]{8}\.js$/.test(file));
const scripts = files.filter((file) => /\.m?js$/.test(file) && !languages.includes(file));
const styles = files.filter((file) => file.endsWith('.css'));
if (!scripts.length || !styles.length) {
  console.error('The web build has no scripts or no styles: run `pnpm build` first.');
  process.exit(1);
}
const total = (list) => list.reduce((sum, file) => sum + size(file), 0);

const measured = {
  all_js_kib: total(scripts),
  all_css_kib: total(styles),
  largest_js_kib: Math.max(...scripts.map(size)),
  largest_language_kib: Math.max(0, ...languages.map(size)),
};

let failed = false;
for (const [name, value] of Object.entries(measured)) {
  const budget = budgets[name];
  const over = budget === undefined || value > budget;
  failed ||= over;
  console.log(`${over ? 'OVER' : 'ok  '} ${name.padEnd(16)} ${value.toFixed(1).padStart(8)} KiB  budget ${budget ?? 'missing'}`);
}
process.exit(failed ? 1 : 0);
