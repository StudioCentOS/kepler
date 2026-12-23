import { describe, expect, it } from 'vitest';
import { alreadyThere, bringIn, readChecklist } from './checklist';

const text = `# Roadmap
Some words.
- [x] \`P1\` First money. **Proof:** the receipt.

## F1 · Sales
- [~] \`F1.1\` Price list from the _whole_ **my_register**. Missing: the check. **Who:** lead.
  More about it.
  - [ ] a smaller step
- [ ] \`F1.2\` One page each
## Notes
Nothing to do here.
\`\`\`
- [ ] not a box
\`\`\`
## Done part
- [x] Written down
`;

describe('a roadmap as cards', () => {
  it('keeps headings, codes, depth and state, and reads no example', () => {
    expect(readChecklist(text)).toEqual([
      { title: 'P1 · First money', description: '`P1` First money. **Proof:** the receipt.', status: 'done', parent: undefined },
      { title: 'F1 · Sales', description: '', status: 'in_progress' },
      { title: 'F1.1 · Price list from the whole my_register', description: '`F1.1` Price list from the _whole_ **my_register**. Missing: the check. **Who:** lead.\nMore about it.', status: 'in_progress', parent: 1 },
      { title: 'a smaller step', description: 'a smaller step', status: 'todo', parent: 2 },
      { title: 'F1.2 · One page each', description: '`F1.2` One page each', status: 'todo', parent: 1 },
      { title: 'Done part', description: '', status: 'done' },
      { title: 'Written down', description: 'Written down', status: 'done', parent: 5 },
    ]);
  });

  it('adds only what is missing, under the card that is there, and never twice', async () => {
    const list = readChecklist(text);
    const tasks = [{ id: 'mine', title: 'F1 · Sales, renamed', projectId: 'p' }, { id: 'other', title: 'P1 · First money', projectId: 'q' }];
    const made: Array<[string, string | undefined]> = [];
    const create = async (card: { title: string }, parent?: string): Promise<string> => {
      made.push([card.title, parent]);
      tasks.push({ id: `n${made.length}`, title: card.title, projectId: 'p' });
      return `n${made.length}`;
    };
    expect(await bringIn(list, alreadyThere(list, tasks, 'p'), create)).toBe(6);
    expect(made[1]).toEqual(['F1.1 · Price list from the whole my_register', 'mine']);
    expect(made[2]).toEqual(['a smaller step', 'n2']);
    expect(await bringIn(list, alreadyThere(list, tasks, 'p'), create)).toBe(0);
  });
});
