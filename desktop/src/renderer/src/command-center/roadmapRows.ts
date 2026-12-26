import type { RoadmapRow } from '../../../shared/roadmap';

export type RoadmapFilter = 'all' | 'mine' | 'nobody';

export interface ThemeRows {
  theme: string;
  rows: RoadmapRow[];
  total: number;
  closed: number;
}

export const STATE_WORDS: Record<RoadmapRow['state'], string> = {
  open: 'Still open',
  in_progress: 'In progress',
  merged: 'Merged',
  online: 'Online',
  proved: 'Proved',
  double: 'Double',
  dropped: 'Not to be done',
};

export function matches(row: RoadmapRow, filter: RoadmapFilter, query: string, project = ''): boolean {
  if (project && row.projectId !== project) return false;
  if (filter === 'mine' && !row.waitingForOwner) return false;
  if (filter === 'nobody' && (row.closed || (row.follower && !row.followerStopped))) return false;
  const words = query.trim().toLowerCase();
  return !words || [row.key, row.title, row.words, row.follower ?? ''].some((text) => text.toLowerCase().includes(words));
}

/** The rows to show under their themes. The count is of the whole theme, whatever the filter hides. */
export function byTheme(rows: readonly RoadmapRow[], shown: (row: RoadmapRow) => boolean, counted: (row: RoadmapRow) => boolean = () => true): ThemeRows[] {
  const themes = new Map<string, ThemeRows>();
  for (const row of rows) {
    if (!counted(row)) continue;
    const name = row.theme.toLowerCase();
    const theme = themes.get(name) ?? { theme: row.theme, rows: [], total: 0, closed: 0 };
    theme.total += 1;
    if (row.closed) theme.closed += 1;
    if (shown(row)) theme.rows.push(row);
    themes.set(name, theme);
  }
  // What has work left comes first; rows without a theme come last.
  return [...themes.values()]
    .filter((theme) => theme.rows.length > 0)
    .map((theme) => ({ ...theme, rows: [...theme.rows].sort((a, b) => Number(a.closed) - Number(b.closed)) }))
    .sort((a, b) =>
      Number(!a.theme) - Number(!b.theme)
      || Number(a.closed === a.total) - Number(b.closed === b.total)
      || a.theme.localeCompare(b.theme));
}
