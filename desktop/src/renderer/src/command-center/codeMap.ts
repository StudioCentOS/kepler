import type { CodeLink, CodePart } from '../../../shared/commandCenter';

export const partName = (path: string): string => path || 'Top of the repository';

/** The folders above an open one, from the top, each with the path that opens it. */
export function trail(inside: string): Array<{ name: string; path: string }> {
  const steps = inside ? inside.split('/') : [];
  return [{ name: 'Whole repository', path: '' }, ...steps.map((name, index) => ({ name, path: steps.slice(0, index + 1).join('/') }))];
}

/** A long path keeps its end, which is what tells two folders apart. */
export function shortPart(path: string, most = 26): string {
  const name = partName(path);
  return name.length > most ? `…${name.slice(name.length - most + 1)}` : name;
}

export const COLUMNS = 4;

/**
 * The column of each part: what uses the others on the left, what everybody uses on the right. Two parts that
 * use each other would chase one another for ever, so the weaker direction does not count.
 */
export function columnsOf(parts: readonly CodePart[], links: readonly CodeLink[]): Map<string, number> {
  const weight = new Map(links.map((link) => [`${link.from}\n${link.to}`, link.files]));
  const next = new Map<string, string[]>();
  for (const { from, to, files } of links) {
    const back = weight.get(`${to}\n${from}`) ?? 0;
    if (files > back || (files === back && from < to)) next.set(from, [...(next.get(from) ?? []), to]);
  }
  const depth = new Map<string, number>();
  const open = new Set<string>();
  const measure = (part: string): number => {
    const known = depth.get(part);
    if (known !== undefined) return known;
    if (open.has(part)) return -1;
    open.add(part);
    const far = 1 + Math.max(-1, ...(next.get(part) ?? []).map(measure));
    open.delete(part);
    depth.set(part, far);
    return far;
  };
  for (const part of parts) measure(part.path);
  const deepest = Math.max(1, ...depth.values());
  const last = Math.min(deepest, COLUMNS - 1);
  return new Map(parts.map(({ path }) => [path, Math.round(((deepest - depth.get(path)!) / deepest) * last)]));
}
