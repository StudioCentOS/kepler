// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import { chatOf, hashOf, placeOf, projectOf, showAddress } from './place';

describe('the address of a page', () => {
  it('goes from the page to the address and back', () => {
    for (const [view, inbox, hash, place] of [
      ['automations', true, '#inbox', 'inbox'],
      ['automations', false, '#automations', 'automations'],
      ['plugins', false, '#market', 'plugins'],
      ['board', false, '#board', 'board'],
    ] as const) {
      expect(hashOf(view, inbox)).toBe(hash);
      expect(placeOf(hash)).toBe(place);
    }
    expect(hashOf('mission_control', false)).toBe('');
  });

  it('finds a project by name, key or id, and no other', () => {
    const projects = [{ id: 'p1', key: 'SHOP', name: 'My shop' }];
    for (const hash of ['#project=my%20shop', '#project=SHOP', '#project=p1']) expect(projectOf(hash, projects)).toBe(projects[0]);
    for (const hash of ['#project=', '#project=my', '#project=%', '#board', '']) expect(projectOf(hash, projects)).toBeNull();
  });

  it('names a conversation, and nothing else does', () => {
    expect(chatOf('#chat=stream-1a2b')).toBe('stream-1a2b');
    for (const hash of ['#chat=', '#chat=a%20b', '#project=a', '#board', '']) expect(chatOf(hash)).toBeNull();
  });

  it('leaves alone a word that is not a page', () => {
    expect(placeOf('#access_token=abc')).toBeNull();
    expect(placeOf('')).toBeNull();
    expect(placeOf('#toString')).toBeNull();
  });

  it('keeps the rest of the address and adds no step to go back', () => {
    window.history.replaceState(null, '', '/app/?invite=1');
    const steps = window.history.length;
    showAddress('#brain');
    expect(window.location.pathname + window.location.search + window.location.hash).toBe('/app/?invite=1#brain');
    showAddress('');
    expect(window.location.href.endsWith('/app/?invite=1')).toBe(true);
    expect(window.history.length).toBe(steps);
  });
});
