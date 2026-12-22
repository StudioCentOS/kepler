import { describe, expect, it } from 'vitest';
import { describeDaemon, describeRealtime, describeRoutes } from './runtimeDiagnostics';

describe('describeDaemon', () => {
  it('does not call a switched-off daemon a fault', () => {
    const paused = describeDaemon({ enabled: false });
    expect(paused.label).toBe('Paused');
    expect(paused.tone).toBe('neutral');
    expect(paused.reason.length).toBeGreaterThan(0);
  });

  it('reports an enabled daemon', () => {
    expect(describeDaemon({ enabled: true })).toMatchObject({ label: 'Enabled', tone: 'ok' });
  });

  it('reports an unloaded state as unknown, with a reason', () => {
    for (const state of [null, undefined]) {
      const unknown = describeDaemon(state);
      expect(unknown.label).toBe('Unknown');
      expect(unknown.reason).toContain('not been loaded');
    }
  });
});

describe('describeRealtime', () => {
  it('is connected with no warning', () => {
    expect(describeRealtime(true)).toMatchObject({ label: 'Connected', tone: 'ok' });
  });

  it('never says Reconnecting without a reason', () => {
    const bare = describeRealtime(false);
    expect(bare.label).toBe('Reconnecting');
    expect(bare.reason).toContain('has not reported a phase');
  });

  it('exposes the phase, the attempt and the last error of a failed connection', () => {
    const failed = describeRealtime(false, { phase: 'backoff', attempt: 3, lastError: 'HTTP 503.' });
    expect(failed.reason).toBe('Phase: backoff. Attempt 3. Last error: HTTP 503.');
  });

  it('ignores an attempt count of zero', () => {
    expect(describeRealtime(false, { phase: 'connecting', attempt: 0 }).reason).toBe('Phase: connecting.');
  });
});

describe('describeRoutes', () => {
  it('sends the user to Models & Keys when no route exists', () => {
    const none = describeRoutes(0);
    expect(none.opensModels).toBe(true);
    expect(none.reason).toContain('Models & Keys');
  });

  it('says what Models & Keys says when the chat has a model that answers', () => {
    const now = describeRoutes(0, { name: 'Claude Sonnet', available: true });
    expect(now).toMatchObject({ label: 'Answers', tone: 'ok' });
    expect(now.reason).toBe('The chat uses Claude Sonnet. No model of your own is connected.');
    expect(describeRoutes(0, { name: 'Free 1', available: false }).tone).toBe('warn');
  });

  it('does not send the user anywhere when routes exist', () => {
    expect(describeRoutes(1)).toMatchObject({ label: '1 configured', tone: 'ok' });
    expect(describeRoutes(1).opensModels).toBeUndefined();
    expect(describeRoutes(4).reason).toBe('4 model routes are configured.');
  });
});
