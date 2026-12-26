import { describe, expect, it } from 'vitest';
import { catalogs, interfaceMessages, messagesOf } from '../../../../scripts/i18nMessages.mjs';
import { resolveLanguage } from './language';

describe('resolveLanguage', () => {
  it('follows the choice, then the computer, and speaks English when it knows neither', () => {
    expect(resolveLanguage('it', ['en-US'])).toBe('it');
    expect(resolveLanguage('en', ['it-IT'])).toBe('en');
    expect(resolveLanguage('system', ['it-IT', 'en'])).toBe('it');
    expect(resolveLanguage('system', ['fr-FR'])).toBe('en');
    expect(resolveLanguage('system', [])).toBe('en');
  });
});

describe('messagesOf', () => {
  it('lists each form of a sentence and leaves the words of the program out', () => {
    const { found, pieces } = messagesOf('const a = <p className="big one">{n} task{n === 1 ? "" : "s"} left</p>; if (s === "in progress now") go();', 'a.tsx');
    expect([...found.keys()]).toEqual(['{0} task left', '{0} tasks left']);
    expect([...pieces].sort()).toEqual(['left', 's', 'task']);
  });
});

describe('the translations', () => {
  const { found } = interfaceMessages();
  const holes = (text: string): string[] => (text.match(/\{\d+\}/g) ?? []).sort();

  it.each(catalogs().map((catalog) => [catalog.name, catalog] as const))('%s has every text of the interface, with its values', (_, { messages }) => {
    expect([...found.keys()].filter((key) => !(key in messages))).toEqual([]);
    expect(Object.entries(messages).filter(([from, to]) => holes(from).join() !== holes(to).join())).toEqual([]);
  });
});
