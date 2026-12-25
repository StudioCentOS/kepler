// Finds the words of a screen in a catalog. A text that is not in it stays as it was written.
import { isValidElement, type ReactNode } from 'react';

export interface Catalog {
  /** Fixed text that sits beside a value or an element inside one sentence. */
  pieces: string[];
  /** English message to translation; `{0}` stands for what the screen puts there. */
  messages: Record<string, string>;
}

export interface Translator {
  text: (value: string) => string;
  children: (value: ReactNode) => ReactNode;
  /** Names people gave to their own things: never translated, whole or inside a sentence. */
  keepNames: (names: Iterable<string>) => void;
  /** Titles and goals people wrote: a sentence of theirs is not mistaken for one of ours. */
  keepSentences: (sentences: Iterable<string>) => void;
}

const HOLE = /\{(\d+)\}/g;
const MEMORY = 5000;
const squeeze = (value: string): string => value.replace(/\s+/g, ' ').trim();

interface Shape { match: RegExp; order: number[]; to: string; fixed: number }

/** Sentences with a value in them, found by their first fixed word; the ones that start with a value are tried last. */
function shapesOf(messages: Record<string, string>): (value: string) => Shape[] {
  const byStart = new Map<string, Shape[]>();
  for (const [from, to] of Object.entries(messages)) {
    if (!from.includes('{0}')) continue;
    const fixed = from.replace(HOLE, '');
    // Two short words around a value fit too many sentences that are not ours.
    if ((fixed.match(/\p{L}/gu) ?? []).length < 5) continue;
    const order: number[] = [];
    const source = from.split(/(\{\d+\})/).map((part) => {
      const hole = /^\{(\d+)\}$/.exec(part);
      if (!hole) return part.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
      order.push(Number(hole[1]));
      return '(.*?)';
    }).join('');
    const start = /^[^\s{]+(?=\s)/.exec(from)?.[0] ?? '';
    byStart.set(start, [...(byStart.get(start) ?? []), { match: new RegExp(`^${source}$`, 's'), order, to, fixed: fixed.length }]);
  }
  for (const list of byStart.values()) list.sort((a, b) => b.fixed - a.fixed);
  return (value) => [...(byStart.get(/^\S+/.exec(value)?.[0] ?? '') ?? []), ...(byStart.get('') ?? [])];
}

export function createTranslator(catalog: Catalog): Translator {
  const messages = new Map(Object.entries(catalog.messages));
  const pieces = new Set(catalog.pieces);
  for (const key of messages.keys()) {
    if (!key.includes('{0}')) continue;
    for (const run of key.split(HOLE)) if (run.trim() && !/^\d+$/.test(run)) pieces.add(run.trim());
  }
  const shapes = shapesOf(catalog.messages);
  const names = new Set<string>();
  const sentences = new Set<string>();
  const remembered = new Map<string, string>();

  const text = (value: string): string => {
    const known = remembered.get(value);
    if (known !== undefined) return known;
    const key = squeeze(value);
    let result = value;
    if (/\p{L}{2}/u.test(key) && !names.has(key)) {
      const [, before = '', after = ''] = /^(\s*)[\s\S]*?(\s*)$/.exec(value) ?? [];
      const whole = messages.get(key);
      if (whole !== undefined) result = before + whole + after;
      else if (key.length < 400 && !sentences.has(key)) {
        for (const shape of shapes(key)) {
          const found = shape.match.exec(key);
          if (!found) continue;
          const values: string[] = [];
          shape.order.forEach((hole, index) => { values[hole] = messages.get(found[index + 1]) ?? found[index + 1]; });
          result = before + shape.to.replace(HOLE, (_, hole: string) => values[Number(hole)] ?? '') + after;
          break;
        }
      }
    }
    if (remembered.size >= MEMORY) remembered.clear();
    remembered.set(value, result);
    return result;
  };

  const children = (value: ReactNode): ReactNode => {
    if (typeof value === 'string') return text(value);
    if (!Array.isArray(value)) return value;
    const parts = (value as ReactNode[]).filter((part) => part !== null && part !== undefined && typeof part !== 'boolean' && part !== '');
    if (!parts.some((part) => typeof part === 'string')) return value.map(children);
    const loose = (part: ReactNode): boolean => isValidElement(part) || Array.isArray(part);
    let from = 0;
    let to = parts.length;
    while (from < to && loose(parts[from])) from += 1;
    while (to > from && loose(parts[to - 1])) to -= 1;
    const whole = sentence(parts);
    if (whole) return whole;
    const inner = from || to < parts.length ? sentence(parts.slice(from, to)) : null;
    if (inner) return [...parts.slice(0, from).map(children), ...inner, ...parts.slice(to).map(children)];
    return value.map(children);
  };

  /** The fixed parts name the sentence, the others are its values: the translation may put them in another order. */
  const sentence = (parts: ReactNode[]): ReactNode[] | null => {
    const holes: ReactNode[] = [];
    const key = squeeze(parts.map((part) => {
      if (typeof part === 'string' && (!part.trim() || pieces.has(squeeze(part)))) return part;
      holes.push(part);
      return `{${holes.length - 1}}`;
    }).join(''));
    const to = messages.get(key);
    if (to === undefined) return null;
    const first = parts[0];
    const last = parts[parts.length - 1];
    const before = typeof first === 'string' ? /^\s*/.exec(first)![0] : '';
    const after = typeof last === 'string' && last.trim() ? /\s*$/.exec(last)![0] : '';
    const out = to.split(/(\{\d+\})/).filter(Boolean).map((part) => {
      const hole = /^\{(\d+)\}$/.exec(part);
      return hole ? children(holes[Number(hole[1])]) : part;
    });
    return [before, ...out, after].filter((part) => part !== '');
  };

  const keep = (target: Set<string>, values: Iterable<string>): void => {
    let added = false;
    for (const value of values) {
      const key = squeeze(value);
      if (key && !target.has(key)) { target.add(key); added = true; }
    }
    if (added) remembered.clear();
  };
  return { text, children, keepNames: (values) => keep(names, values), keepSentences: (values) => keep(sentences, values) };
}
