import { test } from 'vitest';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import {
  buildArtifactVersions,
  classifyDayBucket,
  contrastRatioHex,
  describeStepState,
  groupItemsByDay,
  safeDownloadFilename,
  sliceWithShowMore,
} from './uiPrimitives';

test('groupItemsByDay buckets timestamps into Today, Yesterday, Previous 7 days, and Earlier', () => {
  const now = new Date(2026, 11, 5, 14, 0, 0).getTime(); // Dec 5 2026 14:00 local
  const items = [
    { id: 't1', ts: new Date(2026, 11, 5, 10, 0, 0).toISOString() },
    { id: 'y1', ts: new Date(2026, 11, 4, 15, 0, 0).toISOString() },
    { id: 'w1', ts: new Date(2026, 11, 1, 12, 0, 0).toISOString() },
    { id: 'e1', ts: new Date(2026, 10, 15, 12, 0, 0).toISOString() },
  ];

  assert.equal(classifyDayBucket(items[0].ts, now), 'today');
  assert.equal(classifyDayBucket(items[1].ts, now), 'yesterday');
  assert.equal(classifyDayBucket(items[2].ts, now), 'previous_7_days');
  assert.equal(classifyDayBucket(items[3].ts, now), 'earlier');

  const grouped = groupItemsByDay(items, (i) => i.ts, now);
  assert.deepEqual(
    grouped.map((g) => g.label),
    ['Today', 'Yesterday', 'Previous 7 days', 'Earlier'],
  );
});

test('sliceWithShowMore caps visible rows and calculates remaining count accurately', () => {
  const rows = Array.from({ length: 25 }, (_, i) => i + 1);
  const firstPage = sliceWithShowMore(rows, 15);
  assert.equal(firstPage.visible.length, 15);
  assert.equal(firstPage.remaining, 10);
  assert.equal(firstPage.hasMore, true);

  const all = sliceWithShowMore(rows, 30);
  assert.equal(all.visible.length, 25);
  assert.equal(all.remaining, 0);
  assert.equal(all.hasMore, false);
});

test('describeStepState maps all 5 mission step states with distinct text and shape', () => {
  assert.equal(describeStepState('ready').label, 'Ready');
  assert.equal(describeStepState('ready').shape, 'circle');
  assert.equal(describeStepState('running').label, 'Running');
  assert.equal(describeStepState('running').shape, 'spinner');
  assert.equal(describeStepState('queued').label, 'Waiting for machine');
  assert.equal(describeStepState('queued').shape, 'clock');
  assert.equal(describeStepState('awaiting_authorization').label, 'Blocked');
  assert.equal(describeStepState('awaiting_authorization').shape, 'shield');
  assert.equal(describeStepState('done').label, 'Completed');
  assert.deepEqual(['unproven', 'running', 'stopped'].map((status) => describeStepState(status).label), ['Not proven', 'Running', 'Stopped']);
  assert.equal(describeStepState('unproven').tone, 'warn');
  // Each tone has its colour: names that differ left every label grey.
  const css = fs.readFileSync(new URL('./commandCenter.css', import.meta.url), 'utf8');
  for (const tone of ['accent', 'warn', 'danger', 'ok']) assert.ok(css.includes(`.kp-step-badge--${tone} {`), tone);
  assert.equal(describeStepState('done').shape, 'check');
});

test('buildArtifactVersions and safeDownloadFilename produce deterministic versions and filenames', () => {
  const versions = buildArtifactVersions([
    { item: { kind: 'plan', title: 'Auth Refactor Plan' }, createdAt: '2026-12-05T10:00:00Z' },
    { item: { kind: 'plan', title: 'Auth Refactor Plan' }, createdAt: '2026-12-05T10:12:00Z' },
  ]);
  assert.equal(versions.length, 2);
  assert.equal(versions[0].version, 1);
  assert.equal(versions[1].version, 2);
  assert.equal(versions[1].total, 2);
  assert.equal(safeDownloadFilename('Auth Refactor Plan (v2)!', 'md'), 'auth-refactor-plan-v2.md');
});

test('both themes in commandCenter.css satisfy WCAG AAA body (7:1) and AA secondary (4.5:1) contrast', () => {
  const cssPath = path.resolve(process.cwd(), 'src/renderer/src/command-center/commandCenter.css');
  const css = fs.readFileSync(cssPath, 'utf8');
  const themeIds = ['catppuccin-mocha', 'catppuccin-latte'];

  for (const id of themeIds) {
    const escaped = id.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    const regex = new RegExp(`\\[data-cc-theme=['"]${escaped}['"]\\][^{]*\\{([^}]+)\\}`);
    const match = css.match(regex);
    assert.ok(match, `Missing theme block for ${id}`);
    const block = match[1];
    const readVar = (name: string): string => {
      const m = block.match(new RegExp(`${name}:\\s*(#[0-9a-fA-F]{3,6})`));
      assert.ok(m, `Missing ${name} in theme ${id}`);
      return m[1];
    };

    const bg = readVar('--cc-bg');
    const surface = readVar('--cc-surface');
    const surface2 = readVar('--cc-surface-2');
    const text = readVar('--cc-text');
    const text2 = readVar('--cc-text-2');
    const text3 = readVar('--cc-text-3');
    const accent = readVar('--cc-accent');
    const accentSolid = readVar('--cc-accent-solid');
    const primaryFg = readVar('--cc-primary-fg');
    const ok = readVar('--cc-ok');
    const warn = readVar('--cc-warn');
    const danger = readVar('--cc-danger');

    assert.ok(contrastRatioHex(text, bg) >= 7.0, `${id} text/bg < 7:1 (${contrastRatioHex(text, bg)})`);
    assert.ok(contrastRatioHex(text, surface) >= 7.0, `${id} text/surface < 7:1 (${contrastRatioHex(text, surface)})`);
    assert.ok(contrastRatioHex(text, surface2) >= 7.0, `${id} text/surface2 < 7:1 (${contrastRatioHex(text, surface2)})`);
    assert.ok(contrastRatioHex(text2, bg) >= 4.5, `${id} text2/bg < 4.5:1 (${contrastRatioHex(text2, bg)})`);
    assert.ok(contrastRatioHex(text2, surface) >= 4.5, `${id} text2/surface < 4.5:1 (${contrastRatioHex(text2, surface)})`);
    assert.ok(contrastRatioHex(text3, bg) >= 4.5, `${id} text3/bg < 4.5:1 (${contrastRatioHex(text3, bg)})`);
    assert.ok(contrastRatioHex(text3, surface) >= 4.5, `${id} text3/surface < 4.5:1 (${contrastRatioHex(text3, surface)})`);
    assert.ok(contrastRatioHex(primaryFg, accentSolid) >= 4.5, `${id} primaryFg/accentSolid < 4.5:1 (${contrastRatioHex(primaryFg, accentSolid)})`);
    assert.ok(contrastRatioHex(accent, bg) >= 4.5, `${id} accent/bg < 4.5:1 (${contrastRatioHex(accent, bg)})`);
    assert.ok(contrastRatioHex(ok, bg) >= 4.5, `${id} ok/bg < 4.5:1 (${contrastRatioHex(ok, bg)})`);
    assert.ok(contrastRatioHex(warn, bg) >= 4.5, `${id} warn/bg < 4.5:1 (${contrastRatioHex(warn, bg)})`);
    assert.ok(contrastRatioHex(danger, bg) >= 4.5, `${id} danger/bg < 4.5:1 (${contrastRatioHex(danger, bg)})`);
  }
});
