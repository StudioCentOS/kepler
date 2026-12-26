import { test } from 'vitest';
import assert from 'node:assert/strict';
import {
  AUTCIR_THEMES,
  filterThemesByCollection,
  getThemeById,
  resolveThemeId,
} from './themes';

test('theme registry is the er0s night and day pair and nothing else', () => {
  assert.equal(AUTCIR_THEMES.length, 2);
  const ids = new Set(AUTCIR_THEMES.map((t) => t.id));
  assert.ok(ids.has('catppuccin-mocha'));
  assert.ok(ids.has('catppuccin-latte'));
  assert.ok(!ids.has('tokyo-night'));
  assert.ok(!ids.has('nord'));
  assert.ok(!ids.has('gruvbox-dark'));
  assert.ok(!ids.has('rose-pine'));
  assert.ok(!ids.has('dracula-pro'));
  assert.ok(!ids.has('one-dark-pro'));
  assert.ok(!ids.has('everforest'));
  assert.ok(!ids.has('kepler-night'));
  assert.ok(!ids.has('vdo-studio'));
  assert.ok(!ids.has('antigravity-dark'));
  assert.ok(!ids.has('antigravity-light'));
  assert.ok(!ids.has('claude-parchment'));
});

test('resolveThemeId resolves explicit themes, the light pair, and falls back to the base palette', () => {
  assert.equal(resolveThemeId('catppuccin-mocha'), 'catppuccin-mocha');
  // A theme that was removed falls back to the dark base instead of breaking the page.
  assert.equal(resolveThemeId('tokyo-night'), 'catppuccin-mocha');
  assert.equal(resolveThemeId('light'), 'catppuccin-latte');
  assert.equal(resolveThemeId('unknown-theme'), 'catppuccin-mocha');
  assert.equal(resolveThemeId(null), 'catppuccin-mocha');
  assert.equal(getThemeById('catppuccin-latte').mode, 'light');
});

test('filterThemesByCollection narrows by IDE theme collection and search query', () => {
  const keplerThemes = filterThemesByCollection('kepler');
  assert.equal(keplerThemes.length, 2);
  assert.ok(keplerThemes.every((t) => t.family === 'Kepler'));

  const editorialThemes = filterThemesByCollection('editorial');
  assert.equal(editorialThemes.length, 0);

  const both = filterThemesByCollection('all', 'er0s');
  assert.equal(both.length, 2);
});
