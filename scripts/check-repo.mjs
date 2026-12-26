#!/usr/bin/env node
// Repository hygiene, run in CI: the repository is public and written in English.
//   1. No Italian prose in tracked text files.
//   2. No network address of a real machine in documentation.
//   3. Every relative link in a markdown file points at something that exists.
//   4. No two programs are installed under one name: the last one copied would replace the other.
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const tracked = execFileSync('git', ['ls-files', '-z'], { cwd: root, encoding: 'utf8' }).split('\0').filter(Boolean);

// Translations of the interface, generated and vendored files, and binaries.
const SKIP = /(^|\/)(i18n|locales|vendor|affectui|node_modules|markdownFixtures)\/|^landing\/src\/scene\/orrery\.js$|lock\.yaml$|\.lock$|\.(png|jpe?g|gif|ico|woff2?|mp4|m4a|pdf|bin|svg|html|icns|webp)$/;
// Code that reads Italian on purpose, because users write it: time expressions and search stop words.
const MULTILINGUAL = new Set([
  'crates/control-plane/src/brain/phase9.rs',
  // TeamSwarm prints its state with Italian field names; the reader has to spell them.
  'desktop/src/renderer/src/command-center/teamSwarm.ts',
  'desktop/src/renderer/src/command-center/teamSwarm.test.ts',
  'scripts/check-repo.mjs',
]);

// One of these words is enough: none of them is an English word or a likely identifier.
const UNMISTAKABLE = /(?<![\p{L}\p{N}_-])(della|delle|degli|dello|nella|nelle|dalla|questo|questa|quando|anche|senza|perché|così|già|più|può|sono|nessun|nessuna|aggiungi|annulla|cartella|compito|squadra|riprova|risulta|pannello)(?![\p{L}\p{N}_-])|(?<![\p{L}\p{N}_'-])è(?![\p{L}\p{N}_'-])/iu;
// These also turn up in English text or code, so two different ones are needed on a line.
const AMBIGUOUS = /(?<![\p{L}\p{N}_-])(il|gli|che|ogni|errore|manca|passo|piano|fermo|stato|turno|del|dal|non|per|con|una|nel)(?![\p{L}\p{N}_-])/giu;
const isItalian = (line) => UNMISTAKABLE.test(line) || new Set((line.match(AMBIGUOUS) ?? []).map((word) => word.toLowerCase())).size >= 2;
// Loopback, "any", link-local, documentation ranges and the cloud metadata address are not a machine of ours.
const PUBLIC_EXAMPLE = /^(127\.|0\.0\.0\.0|255\.|169\.254\.|192\.0\.2\.|198\.51\.100\.|203\.0\.113\.)/;

const problems = [];
for (const file of tracked) {
  const path = join(root, file);
  if (SKIP.test(file) || !existsSync(path)) continue;
  let text;
  try {
    text = readFileSync(path, 'utf8');
  } catch {
    continue; // a submodule or a dangling link
  }
  const markdown = file.endsWith('.md');
  text.split('\n').forEach((line, index) => {
    const at = `${file}:${index + 1}`;
    if (!MULTILINGUAL.has(file) && isItalian(line)) {
      problems.push(`${at}: Italian text`);
    }
    if (!markdown) return;
    for (const [address] of line.matchAll(/\b(?:\d{1,3}\.){3}\d{1,3}\b/g)) {
      if (!PUBLIC_EXAMPLE.test(address)) problems.push(`${at}: network address`);
    }
    for (const [, inline, attribute] of line.matchAll(/\]\(([^)\s]+)(?:\s+"[^"]*")?\)|\b(?:src|href)="([^"]+)"/g)) {
      const target = inline ?? attribute;
      if (/^([a-z]+:|#)/i.test(target)) continue;
      const linked = target.split('#')[0];
      if (linked && !existsSync(resolve(dirname(path), decodeURIComponent(linked)))) {
        problems.push(`${at}: broken link to ${linked}`);
      }
    }
  });
}

// Every program somebody installs, with where its name comes from. The desktop app has one name, however it is installed.
const programs = new Map();
const addProgram = (name, from) => programs.set(name, [...(programs.get(name) ?? []), from]);
for (const file of tracked.filter((name) => /(^|\/)Cargo\.toml$/.test(name))) {
  const manifest = readFileSync(join(root, file), 'utf8');
  for (const [, name] of manifest.matchAll(/^\[\[bin\]\]\s*\nname = "([^"]+)"/gm)) addProgram(name, file);
}
const appCommands = new Set(['kepler-desktop']);
for (const file of ['scripts/install.sh', 'scripts/install-desktop.sh', 'desktop/packaging/arch/PKGBUILD.in']) {
  for (const [, name] of readFileSync(join(root, file), 'utf8').matchAll(/\/bin\/([\w-]+)"/g)) appCommands.add(name);
}
for (const name of appCommands) addProgram(name, 'the desktop app');
for (const [name, from] of programs) {
  if (from.length > 1) problems.push(`two programs are named ${name}: ${from.join(' and ')}`);
}

// The public landing page credits StudioCentOS with the same external link.
const footerCredit = /Built by\s*<a\b(?=[^>]*\bhref="https:\/\/studiocentos\.com")(?=[^>]*\btarget="_blank")(?=[^>]*\brel="noopener")[^>]*>\s*StudioCentOS\s*<\/a>/;
for (const file of ['landing/src/index.html']) {
  if (!footerCredit.test(readFileSync(join(root, file), 'utf8'))) {
    problems.push(`${file}: missing footer link Built by StudioCentOS`);
  }
}

if (problems.length) {
  console.error(problems.join('\n'));
  console.error(`\n${problems.length} problem(s)`);
  process.exit(1);
}
console.log(`repository hygiene: ${tracked.length} tracked files, no problem`);
