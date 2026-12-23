/* Pure UI model helpers for day-grouped conversations, pagination, step state accessibility, and artifact versions. */

export type DayBucketKey = 'today' | 'yesterday' | 'previous_7_days' | 'earlier';

export interface DayBucket<T> {
  key: DayBucketKey;
  label: string;
  items: T[];
}

export const DAY_BUCKET_LABELS: Record<DayBucketKey, string> = {
  today: 'Today',
  yesterday: 'Yesterday',
  previous_7_days: 'Previous 7 days',
  earlier: 'Earlier',
};

const DAY_BUCKET_ORDER: DayBucketKey[] = ['today', 'yesterday', 'previous_7_days', 'earlier'];

export function classifyDayBucket(isoTimestamp: string | undefined, nowMs = Date.now()): DayBucketKey {
  if (!isoTimestamp) return 'earlier';
  const parsed = Date.parse(isoTimestamp);
  if (Number.isNaN(parsed)) return 'earlier';

  const now = new Date(nowMs);
  const startOfToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const startOfYesterday = startOfToday - 24 * 60 * 60 * 1000;
  const startOfLastWeek = startOfToday - 7 * 24 * 60 * 60 * 1000;

  if (parsed >= startOfToday) return 'today';
  if (parsed >= startOfYesterday) return 'yesterday';
  if (parsed >= startOfLastWeek) return 'previous_7_days';
  return 'earlier';
}

export function groupItemsByDay<T>(
  items: T[],
  getTimestamp: (item: T) => string | undefined,
  nowMs = Date.now(),
): Array<DayBucket<T>> {
  const buckets: Record<DayBucketKey, T[]> = {
    today: [],
    yesterday: [],
    previous_7_days: [],
    earlier: [],
  };

  for (const item of items) {
    const key = classifyDayBucket(getTimestamp(item), nowMs);
    buckets[key].push(item);
  }

  return DAY_BUCKET_ORDER
    .filter((key) => buckets[key].length > 0)
    .map((key) => ({
      key,
      label: DAY_BUCKET_LABELS[key],
      items: buckets[key],
    }));
}

export interface PaginatedSlice<T> {
  visible: T[];
  total: number;
  remaining: number;
  hasMore: boolean;
}

export function sliceWithShowMore<T>(items: T[], limit: number): PaginatedSlice<T> {
  const safeLimit = Math.max(1, Math.floor(limit));
  const visible = items.slice(0, safeLimit);
  const remaining = Math.max(0, items.length - visible.length);
  return {
    visible,
    total: items.length,
    remaining,
    hasMore: remaining > 0,
  };
}

export type StepVisualState = 'ready' | 'running' | 'waiting_machine' | 'blocked' | 'completed' | 'failed';

export interface StepStateDescriptor {
  state: StepVisualState;
  label: string;
  shape: 'circle' | 'spinner' | 'clock' | 'shield' | 'check' | 'x';
  tone: 'neutral' | 'accent' | 'warn' | 'danger' | 'ok';
}

/**
 * Maps raw plan/step statuses to explicit non-color-only text and shape descriptors
 * so mission review never relies on hue alone.
 */
export function describeStepState(rawStatus: string, detail?: string): StepStateDescriptor {
  const normalized = (rawStatus || '').toLowerCase().trim();
  const detailLower = (detail || '').toLowerCase();

  if (normalized === 'done' || normalized === 'completed' || normalized === 'succeeded' || normalized === 'verified') {
    return { state: 'completed', label: 'Completed', shape: 'check', tone: 'ok' };
  }
  if (normalized === 'stopped' || normalized === 'cancelled') {
    return { state: 'ready', label: 'Stopped', shape: 'x', tone: 'neutral' };
  }
  if (normalized === 'unproven') {
    return { state: 'completed', label: 'Not proven', shape: 'circle', tone: 'warn' };
  }
  if (normalized === 'failed' || normalized === 'error' || normalized === 'rejected') {
    return { state: 'failed', label: 'Failed', shape: 'x', tone: 'danger' };
  }
  if (
    normalized === 'waiting_machine' ||
    normalized === 'queued' ||
    normalized === 'waiting_for_machine' ||
    (normalized === 'pending' && (detailLower.includes('machine') || detailLower.includes('load') || detailLower.includes('queue')))
  ) {
    return { state: 'waiting_machine', label: 'Waiting for machine', shape: 'clock', tone: 'warn' };
  }
  if (
    normalized === 'blocked' ||
    normalized === 'awaiting_approval' ||
    normalized === 'awaiting_authorization'
  ) {
    return { state: 'blocked', label: 'Blocked', shape: 'shield', tone: 'warn' };
  }
  if (normalized === 'running' || normalized === 'in_progress' || normalized === 'dispatched') {
    return { state: 'running', label: 'Running', shape: 'spinner', tone: 'accent' };
  }
  return { state: 'ready', label: 'Ready', shape: 'circle', tone: 'neutral' };
}

export function parseHexRgb(hex: string): [number, number, number] | null {
  const cleaned = hex.trim();
  if (!cleaned.startsWith('#')) return null;
  let body = cleaned.slice(1);
  if (body.length === 3) {
    body = body
      .split('')
      .map((ch) => ch + ch)
      .join('');
  }
  if (body.length !== 6) return null;
  const r = Number.parseInt(body.slice(0, 2), 16);
  const g = Number.parseInt(body.slice(2, 4), 16);
  const b = Number.parseInt(body.slice(4, 6), 16);
  if (Number.isNaN(r) || Number.isNaN(g) || Number.isNaN(b)) return null;
  return [r, g, b];
}

export function relativeLuminance([r, g, b]: [number, number, number]): number {
  const channel = (v: number): number => {
    const s = v / 255;
    return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
  };
  return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
}

export function contrastRatioHex(fgHex: string, bgHex: string): number {
  const fg = parseHexRgb(fgHex);
  const bg = parseHexRgb(bgHex);
  if (!fg || !bg) return 0;
  const l1 = relativeLuminance(fg);
  const l2 = relativeLuminance(bg);
  const lighter = Math.max(l1, l2);
  const darker = Math.min(l1, l2);
  return Number(((lighter + 0.05) / (darker + 0.05)).toFixed(2));
}

export interface ArtifactVersionEntry<T> {
  version: number;
  total: number;
  createdAt?: string;
  item: T;
}

/**
 * Derives sequential version numbers (v1..vN) for artifacts with matching kind/title across turns.
 */
export function buildArtifactVersions<T extends { kind: string; title: string }>(
  items: Array<{ item: T; createdAt?: string }>,
): Array<ArtifactVersionEntry<T>> {
  const total = items.length;
  return items.map((entry, idx) => ({
    version: idx + 1,
    total,
    createdAt: entry.createdAt,
    item: entry.item,
  }));
}

export function safeDownloadFilename(rawTitle: string, extension: string): string {
  const base = rawTitle
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 64);
  const cleanExt = extension.replace(/^\./, '').toLowerCase() || 'txt';
  return `${base || 'kepler-artifact'}.${cleanExt}`;
}

export function downloadTextArtifact(filename: string, content: string, mimeType = 'text/plain;charset=utf-8'): void {
  const blob = new Blob([content], { type: mimeType });
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = filename;
  document.body.appendChild(link);
  link.click();
  document.body.removeChild(link);
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}
