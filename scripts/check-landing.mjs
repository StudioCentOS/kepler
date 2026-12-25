#!/usr/bin/env node
// Verifies the built landing (landing/site) and the repository paths it links to, run in CI.
import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs';
import { dirname, extname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const site = resolve(root, 'landing/site');
const index = join(site, 'index.html');
const problems = [];
const fail = (message) => problems.push(message);

if (!existsSync(index)) {
  console.error('landing/site/index.html is missing: run npm --prefix landing run build first');
  process.exit(1);
}

const html = readFileSync(index, 'utf8');
const decode = (value) => value.replaceAll('&amp;', '&').replaceAll('&quot;', '"').replaceAll('&#39;', "'");

function check(condition, message) {
  if (!condition) fail(message);
}

function meta(pattern, label) {
  const match = html.match(pattern);
  check(Boolean(match && decode(match[1]).trim()), `index.html: missing ${label}`);
  return match ? decode(match[1]).trim() : '';
}

// Document head and metadata.
check(/<html\b[^>]*\blang="en"/.test(html), 'index.html: missing lang="en"');
check(/<meta\b[^>]*name="viewport"[^>]*content="width=device-width, initial-scale=1"/.test(html), 'index.html: missing responsive viewport');
const title = meta(/<title>([^<]+)<\/title>/, 'title');
const description = meta(/<meta\b[^>]*name="description"[^>]*content="([^"]*)"/, 'meta description');
if (description.length > 165) fail(`index.html: meta description is ${description.length} chars (max 165)`);
const canonical = meta(/<link\b[^>]*rel="canonical"[^>]*href="([^"]+)"/, 'canonical URL');
check(canonical === 'https://kepler.studiocentos.com/', `index.html: canonical must be https://kepler.studiocentos.com/ (got ${canonical})`);
for (const [pattern, label] of [
  [/<meta\b[^>]*property="og:title"[^>]*content="([^"]+)"/, 'og:title'],
  [/<meta\b[^>]*property="og:description"[^>]*content="([^"]+)"/, 'og:description'],
  [/<meta\b[^>]*property="og:image"[^>]*content="([^"]+)"/, 'og:image'],
  [/<meta\b[^>]*name="twitter:card"[^>]*content="([^"]+)"/, 'twitter:card'],
]) meta(pattern, label);
check(title !== '', 'index.html: empty title');
check(html.includes('class="skip"'), 'index.html: missing skip link');
check(html.includes('id="main"'), 'index.html: missing #main target');

const footerCredit = /Built by\s*<a\b(?=[^>]*\bhref="https:\/\/studiocentos\.com")(?=[^>]*\btarget="_blank")(?=[^>]*\brel="noopener")[^>]*>\s*StudioCentOS\s*<\/a>/;
check(footerCredit.test(html), 'index.html: missing footer link Built by StudioCentOS');

// CSP: the page must not carry inline scripts, inline styles or inline event handlers.
let dataBlocks = 0;
for (const match of html.matchAll(/<script\b([^>]*)>([\s\S]*?)<\/script>/g)) {
  const [, attrs, body] = match;
  // A data block is never run, so the policy lets it through: it only has to be readable.
  if (/\btype="application\/ld\+json"/.test(attrs)) {
    dataBlocks += 1;
    try {
      const nodes = JSON.parse(body)['@graph'] ?? [];
      const page = nodes.find((node) => node['@type'] === 'WebSite');
      check(page?.url === canonical, `index.html: the data block names ${page?.url}, not this site`);
      check(nodes.some((node) => node['@type'] === 'Organization' && node['@id'] === page?.publisher?.['@id']), 'index.html: the data block has no publisher');
    } catch (error) {
      fail(`index.html: the data block is not JSON: ${error.message}`);
    }
    continue;
  }
  if (!/\bsrc="[^"]+"/.test(attrs)) fail('index.html: inline <script> without src');
  if (body.trim()) fail('index.html: inline script body violates script-src \'self\'');
}
check(dataBlocks === 1, `index.html: ${dataBlocks} data blocks, expected one`);
check(html.includes('<nav class="family"') && !html.includes('<!-- family-footer.html -->'), 'index.html: missing the family footer');
check(!/<style[\s>]/.test(html), 'index.html: inline <style> violates style-src \'self\'');
check(!/\sstyle="/.test(html), 'index.html: style= attribute violates style-src \'self\'');
check(!/\son[a-z]+\s*=/i.test(html), 'index.html: inline event handler violates script-src \'self\'');

// Headings.
const headings = [...html.matchAll(/<h([1-6])\b/g)].map((m) => Number(m[1]));
check(headings.length > 0 && headings[0] === 1, 'index.html: first heading must be h1');
check(headings.filter((level) => level === 1).length === 1, 'index.html: there must be exactly one h1');
for (let i = 1; i < headings.length; i += 1) {
  if (headings[i] > headings[i - 1] + 1) fail(`index.html: heading jumps from h${headings[i - 1]} to h${headings[i]}`);
}

// Images.
for (const match of html.matchAll(/<img\b([^>]*)>/g)) {
  const attrs = match[1];
  if (!/\balt="[^"]*"/.test(attrs)) fail(`index.html: image without alt: ${attrs.slice(0, 80)}`);
  if (!/\bwidth="\d+"/.test(attrs) || !/\bheight="\d+"/.test(attrs)) fail(`index.html: image without width/height: ${attrs.slice(0, 80)}`);
  const src = attrs.match(/\bsrc="([^"]+)"/)?.[1];
  if (!src) fail(`index.html: image without src: ${attrs.slice(0, 80)}`);
  else check(existsSync(join(site, src.replace(/^\//, ''))), `index.html: missing image ${src}`);
}

// Internal anchors and ARIA/command references.
const ids = new Set([...html.matchAll(/\bid="([^"]+)"/g)].map((m) => m[1]));
for (const match of html.matchAll(/\bhref="#([^"]+)"/g)) {
  if (!ids.has(match[1])) fail(`index.html: anchor #${match[1]} has no target id`);
}
for (const attr of ['aria-labelledby', 'aria-controls', 'commandfor', 'popovertarget']) {
  for (const match of html.matchAll(new RegExp(`\\b${attr}="([^"]+)"`, 'g'))) {
    for (const id of match[1].split(/\s+/)) if (!ids.has(id)) fail(`index.html: ${attr}="${id}" has no target id`);
  }
}
const symbols = new Set([...html.matchAll(/<symbol\b[^>]*\bid="([^"]+)"/g)].map((m) => m[1]));
for (const match of html.matchAll(/<use\b[^>]*\bhref="#([^"]+)"/g)) {
  if (!symbols.has(match[1])) fail(`index.html: SVG use #${match[1]} has no symbol`);
}

// Local files and in-page assets.
const referenced = new Set();
const checkLocal = (raw, context) => {
  if (!raw || raw.startsWith('#') || raw.startsWith('//') || /^[a-z][a-z0-9+.-]*:/i.test(raw) || raw.startsWith('mailto:')) return;
  const clean = decode(raw).split(/[?#]/)[0];
  if (!clean) return;
  referenced.add(clean);
  if (clean === '/app/' || clean.startsWith('/app/')) return;
  const relativePath = clean === '/' ? 'index.html' : clean.replace(/^\//, '');
  const target = join(site, relativePath);
  if (!existsSync(target)) fail(`${context}: missing local path ${raw}`);
};
for (const match of html.matchAll(/\b(?:href|src)="([^"]+)"/g)) checkLocal(match[1], 'index.html');
for (const match of html.matchAll(/url\(([^)]+)\)/g)) {
  const raw = match[1].trim().replace(/^['"]|['"]$/g, '');
  if (raw.startsWith('data:')) continue;
  const target = raw.startsWith('/') ? join(site, raw.slice(1)) : resolve(site, 'landing', raw);
  if (!existsSync(target)) fail(`landing.css: missing url(${raw})`);
}

// Referenced stylesheet and script must exist and parse as non-empty files.
const css = html.match(/<link\b[^>]*rel="stylesheet"[^>]*href="([^"]+)"/)?.[1];
const script = html.match(/<script\b[^>]*type="module"[^>]*src="([^"]+)"/)?.[1];
check(Boolean(css), 'index.html: missing stylesheet link');
check(Boolean(script), 'index.html: missing module script');
if (css) check(existsSync(join(site, css.replace(/^\//, ''))), `index.html: missing stylesheet ${css}`);
if (script) check(existsSync(join(site, script.replace(/^\//, ''))), `index.html: missing script ${script}`);
if (css && existsSync(join(site, css.replace(/^\//, '')))) {
  const cssText = readFileSync(join(site, css.replace(/^\//, '')), 'utf8');
  check(cssText.includes('@font-face'), 'landing.css: missing @font-face rules');
  check(cssText.includes('prefers-reduced-motion'), 'landing.css: missing prefers-reduced-motion rules');
}

// GitHub links must point at real repository paths.
for (const match of html.matchAll(/href="https:\/\/github\.com\/autcir\/kepler\/(?:blob|tree)\/main\/([^"#?]+)"/g)) {
  const repoPath = decode(match[1]).replace(/\/$/, '');
  check(existsSync(join(root, repoPath)), `index.html: GitHub link path does not exist in repo: ${repoPath}`);
}

// Counts quoted on the page must stay true.
const decisions = readdirSync(join(root, 'docs/decisions')).filter((name) => /^\d{4}-.*\.md$/.test(name)).length;
check(html.includes(`<strong>${decisions}</strong><span>decision records</span>`), `index.html: decision record count is not ${decisions}`);
check(html.includes(`${decisions} records of questions already settled`), `index.html: decisions card count is not ${decisions}`);

// Sitemap and robots.
const sitemap = readFileSync(join(site, 'sitemap.xml'), 'utf8');
check(sitemap.includes(`<loc>${canonical}</loc>`), 'sitemap.xml: missing canonical URL');
check(existsSync(join(site, 'robots.txt')), 'robots.txt: missing');

// Size budget so the landing stays fast.
const files = [];
const walk = (dir) => {
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) walk(path);
    else files.push(path);
  }
};
walk(site);
let total = 0;
let scene = 0;
for (const file of files) {
  const size = statSync(file).size;
  // The orrery comes after the page, and never on a data saver: it has a budget of its own.
  if (relative(site, file).startsWith('landing/scene/') && extname(file) !== '.webp') {
    scene += size;
    continue;
  }
  total += size;
  if (size > 350 * 1024) fail(`${relative(site, file)}: ${(size / 1024).toFixed(0)} KiB exceeds 350 KiB`);
}
if (total > 1.5 * 1024 * 1024) fail(`landing total ${(total / 1024).toFixed(0)} KiB exceeds 1.5 MiB`);
if (scene > 750 * 1024) fail(`landing scene ${(scene / 1024).toFixed(0)} KiB exceeds 750 KiB`);

if (problems.length) {
  console.error(`landing checks failed (${problems.length}):`);
  for (const problem of problems) console.error(`  - ${problem}`);
  process.exit(1);
}
console.log(`landing checks passed: ${files.length} files, ${(total / 1024).toFixed(0)} KiB, ${headings.length} headings, ${decisions} decision records`);
