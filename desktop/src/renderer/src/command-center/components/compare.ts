import type { ChatOptions } from '../../../../shared/commandCenter';

/** The free OpenCode models the server offers, as an order names them (`opencode/<provider>/<model>`). */
export function freeOrderModels(options: Pick<ChatOptions, 'clis'>): string[] {
  const cli = options.clis.find((item) => item.id === 'opencode' && item.available);
  const names = (cli?.models ?? []).filter((name) => name.startsWith('opencode/') && name.endsWith('-free'));
  return [...new Set(names)].map((name) => `opencode/${name}`);
}

/** The model an order already names, when it has a `model:` line in its front matter. */
export function orderModel(order: string): string | undefined {
  const match = /^---\r?\n([\s\S]*?)\r?\n---/.exec(order);
  return match ? /^model:\s*(.+)$/m.exec(match[1]!)?.[1]?.trim() : undefined;
}

/** The same order with another worker model: the `model:` line is replaced, or added to the front matter. */
export function withModel(order: string, model: string): string {
  const match = /^---\r?\n([\s\S]*?)\r?\n---/.exec(order);
  if (!match) return order;
  const head = match[1]!;
  const next = /^model:.*$/m.test(head) ? head.replace(/^model:.*$/m, `model: ${model}`) : `model: ${model}\n${head}`;
  return `---\n${next}\n---${order.slice(match[0].length)}`;
}

/** Two different free models to race. The one the plan already uses goes first, so the comparison keeps the person's choice. */
export function pickPair(free: readonly string[], current: string | undefined): [string, string] | null {
  const first = current && free.includes(current) ? current : free[0];
  const second = free.find((model) => model !== first);
  return first && second ? [first, second] : null;
}

/** «deepseek-v4.1-flash-free», the part of an order model a person recognises. */
export function shortModel(model: string): string {
  return model.split('/').pop() ?? model;
}
