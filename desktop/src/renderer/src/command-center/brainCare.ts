// What in a Brain needs a hand: each group says why it matters to the agents that read it.
import type { BrainNoteRecord } from '../../../shared/brainNotes';
import { brainHealth, missingLinks } from './brainGraph';

export interface CareGroup {
  title: string;
  why: string;
  items: Array<{ id: string; detail?: string }>;
  /** A choice to look over, not something wrong. */
  choice?: boolean;
}

const OLD_DAYS = 180;

export function brainCare(notes: BrainNoteRecord[], now = Date.now()): CareGroup[] {
  const written = notes.filter((note) => note.content.trim());
  const groups: CareGroup[] = [
    {
      title: 'Empty',
      why: 'An agent opens them and learns nothing.',
      items: notes.filter((note) => !note.content.trim()).map(({ id }) => ({ id })),
    },
    {
      title: 'Same name',
      why: 'A link to that name can open the wrong one.',
      items: brainHealth(notes, []).duplicates.flat().map((id) => ({ id })),
    },
    {
      title: 'Links to notes that do not exist',
      why: 'Write the note or take the link away.',
      items: missingLinks(notes).map(({ from, title }) => ({ id: from, detail: title })),
    },
    {
      title: 'Not changed for six months',
      why: 'Agents take them as true. Check that they still are.',
      items: written.filter((note) => note.status === 'active' && now - Date.parse(note.updatedAt) > OLD_DAYS * 86_400_000).map(({ id }) => ({ id })),
    },
    {
      title: 'Kept from the agents',
      why: 'Only you read these. Turn on "Agents read this note" in the ones they should follow.',
      items: written.filter((note) => note.status === 'draft').map(({ id }) => ({ id })),
      choice: true,
    },
  ];
  return groups.filter((group) => group.items.length > 0);
}
