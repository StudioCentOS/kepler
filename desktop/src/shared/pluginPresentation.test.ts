import assert from 'node:assert/strict';
import { test } from 'vitest';
import {
  pluginKindExplanation,
  PLUGIN_STAGE_LABELS,
  pluginRequirements,
  pluginStage,
  pluginStageTone,
} from './pluginPresentation';

const noMcp = { installedMcpSlugs: new Set<string>() };
const withMcp = (...slugs: string[]) => ({ installedMcpSlugs: new Set(slugs) });

test('a built-in plugin is native, not installed from a catalog', () => {
  const stage = pluginStage({ installed: true, builtIn: true, enabled: true }, noMcp);
  assert.equal(stage, 'native');
  assert.equal(PLUGIN_STAGE_LABELS[stage], 'Native');
  assert.equal(pluginStageTone(stage), 'ok');
});

test('a plugin that needs a credential is not configured until the vault has it', () => {
  const facts = { installed: true, setupRequired: true, secretEnvVar: 'CLOUDFLARE_API_TOKEN' };
  assert.equal(pluginStage({ ...facts, enabled: true, hasSecret: false }, noMcp), 'needs-setup');
  assert.equal(pluginStage({ ...facts, enabled: true, hasSecret: true }, noMcp), 'configured');
  assert.equal(pluginStageTone('needs-setup'), 'warn');
});

test('a companion MCP server comes with the plugin, installed by itself or not', () => {
  const facts = {
    installed: true,
    setupRequired: true,
    enabled: true,
    secretEnvVar: 'STRIPE_SECRET_KEY',
    companionMcpSlug: 'stripe-mcp',
  };
  assert.equal(pluginStage({ ...facts, hasSecret: true }, noMcp), 'configured');
  assert.equal(pluginStage({ ...facts, hasSecret: false }, withMcp('stripe-mcp')), 'needs-setup');

  const requirements = pluginRequirements({ ...facts, hasSecret: false }, noMcp);
  assert.deepEqual(
    requirements.map((requirement) => [requirement.key, requirement.met]),
    [
      ['secret', false],
      ['companion-mcp', true],
    ],
  );
});

test('a disabled plugin keeps its requirements but is reported as disabled', () => {
  const facts = { installed: true, enabled: false, builtIn: true };
  assert.equal(pluginStage(facts, noMcp), 'disabled');
  assert.match(pluginKindExplanation('disabled'), /none of its capabilities run/);
});

test('a catalog item is available, not installed', () => {
  assert.equal(pluginStage({ installed: false, builtIn: true }, noMcp), 'available');
});

test('a plugin with nothing behind it never reads as installed or ready', () => {
  const facts = { builtIn: true, enabled: true, notConnected: 'Missing: a server.' };
  for (const installed of [true, false]) {
    const stage = pluginStage({ ...facts, installed }, noMcp);
    assert.equal(stage, 'not-connected');
    assert.equal(pluginStageTone(stage), 'muted');
  }
});
