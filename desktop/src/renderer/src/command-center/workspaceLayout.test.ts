import { expect, it } from 'vitest';
import { DEFAULT_LAYOUT_PREFS, prefsToKeep } from './workspaceLayout';

const open = { ...DEFAULT_LAYOUT_PREFS, leftOpen: true, rightOpen: true };
const closed = { ...open, leftOpen: false, rightOpen: false };

it('remembers a sidebar the person closed', () => {
  expect(prefsToKeep(closed, open, false, false)).toMatchObject({ leftOpen: false, rightOpen: false });
});

it('does not remember as closed what a narrow window closed', () => {
  expect(prefsToKeep(closed, open, true, true)).toMatchObject({ leftOpen: true, rightOpen: true });
  expect(prefsToKeep(closed, open, false, true)).toMatchObject({ leftOpen: false, rightOpen: true });
});
