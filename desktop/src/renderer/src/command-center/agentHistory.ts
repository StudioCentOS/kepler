import type { HistoryMessage } from '../../../shared/terminals';

type MeasureKey = 'orders' | 'closed' | 'reopened' | 'proof' | 'unanswered' | 'errors' | 'votes';

/** The same measures for every agent, in the order of the page. */
export const MEASURES: { key: MeasureKey; label: string; time?: boolean }[] = [
  { key: 'orders', label: 'Orders received' },
  { key: 'closed', label: 'Closed with a proof' },
  { key: 'reopened', label: 'Opened again' },
  { key: 'proof', label: 'Time to the proof', time: true },
  { key: 'unanswered', label: 'Messages without an answer' },
  { key: 'errors', label: 'Errors of tools' },
  { key: 'votes', label: 'Your votes' },
];

export const machineOf = (id: string): string => id.split('/')[0] ?? id;

/** Midnight, some days after the day of a moment, where the person is. */
export const dayAfter = (day: Date, days: number): Date => new Date(day.getFullYear(), day.getMonth(), day.getDate() + days);

export const dayOf = (day: Date): string =>
  [day.getFullYear(), String(day.getMonth() + 1).padStart(2, '0'), String(day.getDate()).padStart(2, '0')].join('-');

export const sameDay = (a: Date, b: Date): boolean => dayOf(a) === dayOf(b);

/** Who the other one is: an agent, the person, or nobody known. */
const otherOf = (message: HistoryMessage, id: string): string | null => {
  if (message.from === id) return message.to;
  return message.author === 'person' ? 'you' : message.from;
};

const isOf = (message: HistoryMessage, id: string): boolean => message.from === id || message.to === id;

export const partners = (messages: HistoryMessage[], id: string): string[] => {
  const found = messages.filter((message) => isOf(message, id)).map((message) => otherOf(message, id));
  return [...new Set(found.filter((other) => other !== null))].sort((a, b) => Number(b === 'you') - Number(a === 'you') || a.localeCompare(b));
};

/** The messages of an agent, with one other or with everyone. */
export const between = (messages: HistoryMessage[], id: string, other: string): HistoryMessage[] =>
  messages.filter((message) => isOf(message, id) && (!other || otherOf(message, id) === other));

/** A time as a person says it: one unit, the biggest that fits. */
export function duration(seconds: number): string {
  const [size, unit] = ([[86_400, 'day'], [3_600, 'hour'], [60, 'minute']] as const).find(([size]) => seconds >= size) ?? [1, 'second'];
  return (seconds / size).toLocaleString(undefined, { style: 'unit', unit, unitDisplay: 'long', maximumFractionDigits: size > 60 ? 1 : 0 });
}
