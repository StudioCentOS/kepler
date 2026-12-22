import { describe, expect, it } from 'vitest';
import { changedWords, folderChanges } from './folderChanges';

const DIFF = 'diff --git a/a b/a\n--- a/a\n+++ b/a\n+one\n-two\n+three\ndiff --git a/b b/b\n+++ b/b\n+four\n';

describe('what is not committed in the folder', () => {
  it('counts the files and lines of the diff, and new files apart', () => {
    const found = folderChanges(' M a\n M b\n?? c', DIFF)!;
    expect(found).toEqual({ files: 2, added: 3, removed: 1, fresh: 1 });
    expect(changedWords(found)).toBe('2 files not committed, 1 new file');
  });

  it('never says zero lines', () => {
    expect(folderChanges(' M a', '')).toBeNull();
    expect(changedWords(folderChanges('?? c', '')!)).toBe('1 new file');
  });
});
