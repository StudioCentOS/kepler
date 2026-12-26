import { describe, expect, it } from 'vitest';
import type { LibraryEntry } from '../../../shared/library';
import { asMessage, fileName, searchLibrary, withoutHead } from './librarySearch';

const entry = (id: string, description = ''): LibraryEntry => ({ kind: 'skill', id, name: id, description, byHand: false, updatedAt: '' });

describe('the library', () => {
  it('puts the name before the description', () => {
    const all = [entry('docker', 'also for rust'), entry('rust-anything'), entry('rust')];
    expect(searchLibrary(all, 'rust').map((item) => item.id)).toEqual(['rust', 'rust-anything', 'docker']);
    expect(searchLibrary(all, 'rust also').map((item) => item.id)).toEqual(['docker']);
    expect(searchLibrary(all, ' ')).toEqual(all);
  });

  it('sends a skill by the name in its head and a prompt whole', () => {
    expect(asMessage('skill', 'folder', '---\nname: "My Skill"\ndescription: x\n---\nbody')).toBe('/my-skill ');
    expect(asMessage('skill', 'folder', 'no head')).toBe('/folder ');
    expect(asMessage('prompt', 'a', '# A\nWrite.')).toBe('# A\nWrite.');
  });

  it('reads a text without its head, and keeps a rule in the middle', () => {
    expect(withoutHead('---\nname: x\n---\n# A\n\n---\nB')).toBe('# A\n\n---\nB');
  });

  it('makes a file name of what is typed', () => {
    expect(fileName('/../video/ Launch: teaser? ')).toBe('video/Launch teaser');
  });
});
