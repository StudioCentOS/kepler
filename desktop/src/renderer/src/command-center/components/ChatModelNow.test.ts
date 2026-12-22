import { describe, expect, it } from 'vitest';
import { modelNow } from './ChatModelNow';

const options = {
  default_model: 'free-1',
  endpoint_name: 'OpenVidia',
  clis: [],
  models: [
    { id: 'claude:sonnet', label: 'Claude Sonnet', source: 'claude' as const, available: true },
    { id: 'free-1', label: 'Free 1', source: 'endpoint' as const, available: false },
  ],
};

describe('the model the chat uses now', () => {
  it('says what the message box says when the choice is automatic, not the default of the server', () => {
    const now = modelNow('auto', options);
    expect(now.name).toBe('Claude Sonnet');
    expect(now.note).toContain('Automatic. Runs on Claude');
    expect(now.available).toBe(true);
  });
  it('names a chosen model and its server, and does not call it available when it is not', () => {
    const now = modelNow('free-1', options);
    expect(now.note).toContain('Your choice. Runs on OpenVidia');
    expect(now.available).toBe(false);
  });
  it('goes back to automatic for a model that is no longer offered', () => {
    expect(modelNow('gone', options).name).toBe('Claude Sonnet');
  });
  it('says there is none', () => {
    expect(modelNow(undefined, { models: [], clis: [], default_model: null }, 'other').name).toBe('No model yet');
  });
});
