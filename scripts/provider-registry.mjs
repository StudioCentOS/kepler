#!/usr/bin/env node
// External API provider registry: validate the data manifest, guard commercial enabling, and
// periodically re-read each provider's terms page. No API calls are made here beyond fetching
// the terms pages; this is a registry and a check, not an integration layer.

import { createHash } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';

export const DEFAULT_MANIFEST = resolve(import.meta.dirname, '..', 'config', 'external-providers.json');
export const COMMERCIAL_USE = ['yes', 'restricted', 'no', 'unknown'];
export const STALE_DAYS = 30;
const USER_AGENT = 'Kepler-Provider-Registry/1 (+https://github.com/autcir/kepler)';
const REQUIRED_FIELDS = [
  'id',
  'baseUrl',
  'auth',
  'commercialUse',
  'rateLimits',
  'attribution',
  'termsUrl',
  'fallback',
  'lastVerified',
  'ownerProduct',
];

export function readManifest(path = DEFAULT_MANIFEST) {
  return JSON.parse(readFileSync(path, 'utf8'));
}

export function writeManifest(manifest, path = DEFAULT_MANIFEST) {
  writeFileSync(path, `${JSON.stringify(manifest, null, 2)}\n`);
}

function isNonEmptyString(value) {
  return typeof value === 'string' && value.trim().length > 0;
}

function parseIsoDate(value) {
  if (typeof value !== 'string' || !/^\d{4}-\d{2}-\d{2}$/.test(value)) return null;
  const ms = Date.parse(`${value}T00:00:00Z`);
  if (!Number.isFinite(ms)) return null;
  if (new Date(ms).toISOString().slice(0, 10) !== value) return null;
  return ms;
}

export function daysBetween(fromDate, toDate) {
  const from = parseIsoDate(fromDate);
  const to = parseIsoDate(toDate);
  if (from === null || to === null) return null;
  return Math.floor((to - from) / 86_400_000);
}

export function normalizeTermsText(raw, contentType = '') {
  let text = String(raw ?? '');
  if (/html/i.test(contentType) || /<html[\s>]/i.test(text) || /<body[\s>]/i.test(text)) {
    text = text
      .replace(/<!--[\s\S]*?-->/g, ' ')
      .replace(/<script\b[\s\S]*?<\/script>/gi, ' ')
      .replace(/<style\b[\s\S]*?<\/style>/gi, ' ')
      .replace(/<noscript\b[\s\S]*?<\/noscript>/gi, ' ')
      .replace(/<[^>]+>/g, ' ')
      .replace(/&nbsp;/gi, ' ')
      .replace(/&amp;/gi, '&')
      .replace(/&lt;/gi, '<')
      .replace(/&gt;/gi, '>')
      .replace(/&quot;/gi, '"')
      .replace(/&#39;|&apos;/gi, "'");
  }
  return text.replace(/\s+/g, ' ').trim();
}

export function hashTermsText(normalizedText) {
  return `sha256:${createHash('sha256').update(normalizedText, 'utf8').digest('hex')}`;
}

export function validateManifest(manifest) {
  const errors = [];
  if (!manifest || typeof manifest !== 'object' || Array.isArray(manifest)) {
    return { ok: false, errors: ['manifest must be a JSON object'], providers: [] };
  }
  if (manifest.version !== 1) errors.push('manifest.version must be 1');
  if (!Array.isArray(manifest.providers) || manifest.providers.length === 0) {
    errors.push('manifest.providers must be a non-empty array');
    return { ok: false, errors, providers: [] };
  }
  const seen = new Set();
  manifest.providers.forEach((provider, index) => {
    const at = `providers[${index}]${provider && provider.id ? ` (${provider.id})` : ''}`;
    if (!provider || typeof provider !== 'object' || Array.isArray(provider)) {
      errors.push(`${at}: must be an object`);
      return;
    }
    for (const field of REQUIRED_FIELDS) {
      if (!isNonEmptyString(provider[field])) errors.push(`${at}: missing ${field}`);
    }
    if (isNonEmptyString(provider.id)) {
      if (!/^[a-z0-9][a-z0-9-]*$/.test(provider.id)) {
        errors.push(`${at}: id must be lowercase letters, digits and hyphens`);
      }
      if (seen.has(provider.id)) errors.push(`${at}: duplicate id`);
      seen.add(provider.id);
    }
    if (isNonEmptyString(provider.baseUrl) && !/^https:\/\//.test(provider.baseUrl)) {
      errors.push(`${at}: baseUrl must be https://`);
    }
    if (isNonEmptyString(provider.termsUrl) && !/^https:\/\//.test(provider.termsUrl)) {
      errors.push(`${at}: termsUrl must be https://`);
    }
    if (isNonEmptyString(provider.commercialUse) && !COMMERCIAL_USE.includes(provider.commercialUse)) {
      errors.push(`${at}: commercialUse must be one of ${COMMERCIAL_USE.join(', ')}`);
    }
    if (isNonEmptyString(provider.lastVerified) && parseIsoDate(provider.lastVerified) === null) {
      errors.push(`${at}: lastVerified must be YYYY-MM-DD`);
    }
    if (provider.termsDigest != null && !/^sha256:[0-9a-f]{64}$/.test(provider.termsDigest)) {
      errors.push(`${at}: termsDigest must be sha256:<64 hex> or null`);
    }
    if (provider.enabledIn !== undefined) {
      if (!Array.isArray(provider.enabledIn)) {
        errors.push(`${at}: enabledIn must be an array`);
      } else {
        provider.enabledIn.forEach((binding, bindingIndex) => {
          const where = `${at}.enabledIn[${bindingIndex}]`;
          if (!binding || typeof binding !== 'object' || Array.isArray(binding)) {
            errors.push(`${where}: must be an object`);
            return;
          }
          if (!isNonEmptyString(binding.product)) errors.push(`${where}: missing product`);
          if (typeof binding.commercial !== 'boolean') errors.push(`${where}: commercial must be boolean`);
          if (binding.commercial === true && provider.commercialUse !== 'yes') {
            errors.push(
              `${where}: refusing to enable ${provider.id} in commercial product ${binding.product}; commercialUse is ${provider.commercialUse}`,
            );
          }
        });
      }
    }
  });
  return { ok: errors.length === 0, errors, providers: manifest.providers };
}

export function assertCanEnable(provider, product, commercial) {
  if (!isNonEmptyString(product)) throw new Error('product is required');
  if (commercial === true && provider.commercialUse !== 'yes') {
    throw new Error(
      `refusing to enable ${provider.id} in commercial product ${product}: commercialUse is ${provider.commercialUse}`,
    );
  }
}

export function applyEnable(manifest, providerId, product, commercial) {
  const provider = manifest.providers.find((item) => item.id === providerId);
  if (!provider) throw new Error(`unknown provider: ${providerId}`);
  assertCanEnable(provider, product, commercial);
  provider.enabledIn = Array.isArray(provider.enabledIn) ? provider.enabledIn : [];
  const existing = provider.enabledIn.findIndex((binding) => binding.product === product);
  const binding = { product, commercial: commercial === true };
  if (existing >= 0) provider.enabledIn[existing] = binding;
  else provider.enabledIn.push(binding);
  return provider;
}

async function fetchTermsPage(provider, fetchImpl, timeoutMs) {
  const response = await fetchImpl(provider.termsUrl, {
    redirect: 'follow',
    signal: AbortSignal.timeout(timeoutMs),
    headers: {
      'User-Agent': USER_AGENT,
      Accept: 'text/html,application/xhtml+xml,text/plain;q=0.9,*/*;q=0.8',
    },
  });
  if (!response.ok) {
    return { ok: false, httpStatus: response.status };
  }
  const text = await response.text();
  const contentType = response.headers?.get?.('content-type') ?? '';
  const normalized = normalizeTermsText(text, contentType);
  if (!normalized) return { ok: false, httpStatus: response.status, reason: 'empty page' };
  return { ok: true, httpStatus: response.status, digest: hashTermsText(normalized) };
}

export async function checkProviders(manifest, options = {}) {
  const today = options.today ?? new Date().toISOString().slice(0, 10);
  const staleDays = options.staleDays ?? STALE_DAYS;
  const fetchImpl = options.fetchImpl ?? fetch;
  const timeoutMs = options.timeoutMs ?? 20_000;
  const validation = validateManifest(manifest);
  const findings = validation.errors.map((message) => ({ id: null, kind: 'invalid-manifest', message }));
  const rows = [];
  if (!validation.ok) {
    return { date: today, staleDays, providers: rows, findings };
  }
  for (const provider of manifest.providers) {
    const ageDays = daysBetween(provider.lastVerified, today);
    const stale = ageDays === null || ageDays > staleDays;
    let terms;
    try {
      const result = await fetchTermsPage(provider, fetchImpl, timeoutMs);
      if (!result.ok) {
        terms = {
          status: 'unreadable',
          expected: provider.termsDigest ?? null,
          actual: null,
          httpStatus: result.httpStatus ?? null,
        };
        findings.push({
          id: provider.id,
          kind: 'unreadable',
          message: `terms page answered ${result.httpStatus ?? result.reason}`,
        });
      } else if (!provider.termsDigest) {
        terms = {
          status: 'missing-baseline',
          expected: null,
          actual: result.digest,
          httpStatus: result.httpStatus,
        };
        findings.push({
          id: provider.id,
          kind: 'missing-baseline',
          message: 'no recorded terms digest; record a baseline after a person reads the page',
        });
      } else if (provider.termsDigest !== result.digest) {
        terms = {
          status: 'changed',
          expected: provider.termsDigest,
          actual: result.digest,
          httpStatus: result.httpStatus,
        };
        findings.push({
          id: provider.id,
          kind: 'changed',
          message: `terms page changed (${provider.termsDigest} -> ${result.digest})`,
        });
      } else {
        terms = {
          status: 'ok',
          expected: provider.termsDigest,
          actual: result.digest,
          httpStatus: result.httpStatus,
        };
      }
    } catch (error) {
      terms = {
        status: 'unreadable',
        expected: provider.termsDigest ?? null,
        actual: null,
        httpStatus: null,
      };
      findings.push({ id: provider.id, kind: 'unreadable', message: error.message });
    }
    if (stale) {
      findings.push({
        id: provider.id,
        kind: 'stale',
        message: ageDays === null
          ? 'lastVerified is not a date'
          : `last verified ${ageDays} days ago (limit ${staleDays})`,
      });
    }
    rows.push({
      id: provider.id,
      commercialUse: provider.commercialUse,
      ownerProduct: provider.ownerProduct,
      lastVerified: provider.lastVerified,
      ageDays,
      stale,
      terms,
    });
  }
  return { date: today, staleDays, providers: rows, findings };
}

export async function snapshotProviders(manifest, options = {}) {
  const today = options.today ?? new Date().toISOString().slice(0, 10);
  const fetchImpl = options.fetchImpl ?? fetch;
  const timeoutMs = options.timeoutMs ?? 20_000;
  const write = options.write === true;
  const updated = [];
  const unreadable = [];
  for (const provider of manifest.providers) {
    try {
      const result = await fetchTermsPage(provider, fetchImpl, timeoutMs);
      if (!result.ok) {
        unreadable.push({ id: provider.id, httpStatus: result.httpStatus ?? null });
        continue;
      }
      if (write) {
        provider.termsDigest = result.digest;
        provider.lastVerified = today;
      }
      updated.push({ id: provider.id, digest: result.digest });
    } catch (error) {
      unreadable.push({ id: provider.id, error: error.message });
    }
  }
  return { date: today, updated, unreadable };
}

function parseOptions(args) {
  const options = {};
  const positional = [];
  for (let index = 0; index < args.length; index += 1) {
    const arg = args[index];
    if (arg === '--manifest') {
      options.manifest = args[++index];
    } else if (arg === '--today') {
      options.today = args[++index];
    } else if (arg === '--product') {
      options.product = args[++index];
    } else if (arg === '--stale-days') {
      options.staleDays = Number(args[++index]);
    } else if (arg === '--write') {
      options.write = true;
    } else if (arg === '--json') {
      options.json = true;
    } else if (arg === '--strict') {
      options.strict = true;
    } else if (arg === '--commercial') {
      options.commercial = true;
    } else if (arg.startsWith('--')) {
      throw new Error(`unknown option: ${arg}`);
    } else {
      positional.push(arg);
    }
  }
  return { options, positional };
}

function usage() {
  return [
    'Usage:',
    '  node scripts/provider-registry.mjs validate [--manifest FILE] [--json]',
    '  node scripts/provider-registry.mjs check [--manifest FILE] [--today YYYY-MM-DD] [--json] [--strict]',
    '  node scripts/provider-registry.mjs snapshot [--manifest FILE] [--today YYYY-MM-DD] [--write] [--json]',
    '  node scripts/provider-registry.mjs enable <provider-id> --product NAME [--commercial] [--write] [--manifest FILE]',
  ].join('\n');
}

export async function main(argv = process.argv.slice(2)) {
  const [command, ...rest] = argv;
  let parsed;
  try {
    parsed = parseOptions(rest);
  } catch (error) {
    console.error(error.message);
    console.error(usage());
    return 2;
  }
  const { options, positional } = parsed;
  const manifestPath = resolve(options.manifest ?? DEFAULT_MANIFEST);
  if (!command || command === 'help' || command === '--help') {
    console.log(usage());
    return 0;
  }
  if (command === 'validate') {
    const manifest = readManifest(manifestPath);
    const result = validateManifest(manifest);
    if (options.json) {
      console.log(JSON.stringify(result, null, 2));
    } else if (result.ok) {
      console.log(`provider registry: ${result.providers.length} providers valid`);
    } else {
      console.error(result.errors.join('\n'));
      console.error(`\n${result.errors.length} problem(s)`);
    }
    return result.ok ? 0 : 1;
  }
  if (command === 'check') {
    const manifest = readManifest(manifestPath);
    const report = await checkProviders(manifest, {
      today: options.today,
      staleDays: options.staleDays,
    });
    if (options.json) {
      console.log(JSON.stringify(report, null, 2));
    } else {
      console.log(`Provider registry check ${report.date} (stale after ${report.staleDays} days)`);
      for (const row of report.providers) {
        console.log(
          `${row.id}\tcommercialUse=${row.commercialUse}\towner=${row.ownerProduct}\tlastVerified=${row.lastVerified} (${row.ageDays}d)\tterms=${row.terms.status}`,
        );
      }
      if (report.findings.length === 0) {
        console.log('No findings.');
      } else {
        console.log('\nFindings:');
        for (const finding of report.findings) {
          console.log(`- ${finding.id ?? 'manifest'}: [${finding.kind}] ${finding.message}`);
        }
      }
    }
    return options.strict && report.findings.length > 0 ? 1 : 0;
  }
  if (command === 'snapshot') {
    const manifest = readManifest(manifestPath);
    const result = await snapshotProviders(manifest, {
      today: options.today,
      write: options.write === true,
    });
    if (options.write) writeManifest(manifest, manifestPath);
    if (options.json) {
      console.log(JSON.stringify(result, null, 2));
    } else {
      for (const item of result.updated) console.log(`${item.id}\t${item.digest}${options.write ? '\t(recorded)' : ''}`);
      for (const item of result.unreadable) {
        console.log(`${item.id}\tunreadable${item.httpStatus ? ` (HTTP ${item.httpStatus})` : ` (${item.error})`}`);
      }
    }
    return 0;
  }
  if (command === 'enable') {
    const providerId = positional[0];
    if (!providerId || !options.product) {
      console.error(usage());
      return 2;
    }
    const manifest = readManifest(manifestPath);
    try {
      applyEnable(manifest, providerId, options.product, options.commercial === true);
    } catch (error) {
      console.error(error.message);
      return 1;
    }
    if (options.write) {
      const validation = validateManifest(manifest);
      if (!validation.ok) {
        console.error(validation.errors.join('\n'));
        return 1;
      }
      writeManifest(manifest, manifestPath);
    }
    const commercialLabel = options.commercial === true ? 'commercial' : 'non-commercial';
    console.log(`${options.write ? 'enabled' : 'may enable'} ${providerId} in ${options.product} (${commercialLabel})`);
    return 0;
  }
  console.error(`unknown command: ${command}`);
  console.error(usage());
  return 2;
}

if (process.argv[1] && resolve(process.argv[1]) === resolve(new URL(import.meta.url).pathname)) {
  const code = await main();
  process.exit(code);
}
