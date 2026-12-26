import { createElement, Fragment } from 'react';
import { describe, expect, it } from 'vitest';
import { createTranslator } from './translate';

const catalog = {
  pieces: ['Delete', 'task', 'tasks', 'of', 'done', 'Open'],
  messages: {
    Settings: 'IMPOSTAZIONI',
    Done: 'FATTO',
    Platform: 'PIATTAFORMA',
    Open: 'APRI',
    '{0} task': '{0} COMPITO',
    '{0} tasks': '{0} COMPITI',
    '{0} of {1} done': 'FATTI {0} SU {1}',
    'Delete {0}': 'ELIMINA {0}',
    'Created {0} in {1}': 'IN {1} CREATO {0}',
    'Open the {0} page': 'APRI LA PAGINA {0}',
  },
};

describe('createTranslator', () => {
  it('translates a known text and keeps the spaces around it', () => {
    const { text } = createTranslator(catalog);
    expect(text(' Settings ')).toBe(' IMPOSTAZIONI ');
    expect(text('Something new')).toBe('Something new');
  });

  it('puts the values of a sentence where the translation wants them', () => {
    expect(createTranslator(catalog).text('Created a.ts in Kepler')).toBe('IN Kepler CREATO a.ts');
  });

  it('reads the pieces of one element as one sentence, elements included', () => {
    const { children } = createTranslator(catalog);
    const count = createElement('b', null, 3);
    expect(children([3, ' tasks'])).toEqual([3, ' COMPITI']);
    expect(children([count, ' of ', 7, ' done'])).toEqual(['FATTI ', count, ' SU ', 7]);
  });

  it('leaves an icon beside the words it belongs to', () => {
    const icon = createElement('svg');
    expect(createTranslator(catalog).children([icon, 'Settings'])).toEqual([icon, 'IMPOSTAZIONI']);
    expect(createTranslator(catalog).children([icon, 'Delete ', 'x.ts'])).toEqual([icon, 'ELIMINA ', 'x.ts']);
  });

  it('never translates the name of a project, nor reads a sentence of a person as one of ours', () => {
    const translator = createTranslator(catalog);
    expect(translator.text('Open the garden page')).toBe('APRI LA PAGINA garden');
    translator.keepNames(['Platform']);
    translator.keepSentences(['Open the garden page', 'Done']);
    expect(translator.text('Platform')).toBe('Platform');
    expect(translator.text('Open the garden page')).toBe('Open the garden page');
    expect(translator.text('Done')).toBe('FATTO');
  });

  it('keeps the shape React compares when nothing is known', () => {
    const list = [createElement(Fragment, { key: 'a' }), createElement(Fragment, { key: 'b' })];
    expect(createTranslator(catalog).children(list)).toEqual(list);
  });
});
