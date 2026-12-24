/** What a person needs from an order before approving it. The dispatcher still receives the full text. */
export interface PlanOrder {
  goal: string;
  files: string[];
  verify: string;
  vertical: string;
  text: string;
}

export function readOrder(text: string): PlanOrder {
  const frontmatter = /^\s*---\n([\s\S]*?)\n---/.exec(text)?.[1] ?? '';
  const field = (name: string): string => new RegExp(`^${name}:[ \\t]*(.+)$`, 'm').exec(frontmatter)?.[1]?.trim() ?? '';
  const list = /^files:[ \t]*\n((?:[ \t]*-[ \t]+.+\n?)+)/m.exec(frontmatter)?.[1] ?? '';
  return {
    goal: /^GOAL:[ \t]*(.+)$/m.exec(text)?.[1]?.trim() ?? '',
    files: [...list.matchAll(/-[ \t]+(.+)/g)].map((match) => match[1]!.trim()),
    verify: field('verify'),
    vertical: field('vertical'),
    text: text.trim(),
  };
}

/** What a person can change in an order, as plain fields. */
export interface OrderFields {
  goal: string;
  files: string[];
  verify: string;
  steps: string;
}

const PARTS = /^\s*---\n([\s\S]*?)\n---[ \t]*\n?([\s\S]*)$/;

export function orderFields(text: string): OrderFields {
  const { goal, files, verify } = readOrder(text);
  const body = PARTS.exec(text)?.[2] ?? text;
  return { goal, files, verify, steps: body.replace(/^GOAL:[^\n]*\n?/m, '').trim() };
}

/** The order with those fields. Everything else stays: the model, the specialist, what it reads. */
export function rewriteOrder(text: string, next: OrderFields): string {
  const head = (PARTS.exec(text)?.[1] ?? 'model: auto\nkind: file')
    .split('\n')
    .reduce<{ lines: string[]; inFiles: boolean }>(
      (all, line) => {
        const inFiles = /^files:/.test(line) || (all.inFiles && /^[ \t]*-[ \t]/.test(line));
        return { lines: inFiles || /^verify:/.test(line) ? all.lines : [...all.lines, line], inFiles };
      },
      { lines: [], inFiles: false },
    ).lines;
  const files = next.files.map((file) => file.trim()).filter(Boolean);
  if (files.length > 0) head.push('files:', ...files.map((file) => `- ${file}`));
  const verify = next.verify.replace(/\s*\n\s*/g, ' ').trim();
  if (verify) head.push(`verify: ${verify}`);
  return `---\n${head.join('\n')}\n---\nGOAL: ${next.goal.replace(/\s+/g, ' ').trim()}\n${next.steps.trim()}\n`;
}

const ABOUT_THE_CHECK = /byte for byte|tests? pass(es)?\b|check passes/i;

/** What a job is called: what it changes. A goal that only tells how it is checked gives way to the files. */
export function jobTitle(order: PlanOrder): string {
  const names = [...new Set(order.files.map((file) => `\`${file.split('/').pop()}\``))];
  const shown = names.length > 3 ? [...names.slice(0, 2), `${names.length - 2} more files`] : names;
  const title = ABOUT_THE_CHECK.test(order.goal) && shown.length > 0 ? `Change ${shown.join(', ').replace(/, ([^,]*)$/, ' and $1')}` : order.goal;
  // Without a goal the row would be empty.
  if (!title) return shown.length > 0 ? `Change ${shown.join(', ')}` : 'An order without a goal';
  return title.charAt(0).toUpperCase() + title.slice(1);
}

/** The reply without the orders the plan card already shows. Other code blocks stay. */
export function withoutOrderBlocks(reply: string): string {
  return reply
    .replace(/^(`{3,}|~{3,})[^\n]*\n([\s\S]*?)^\1[ \t]*$/gm, (block, _fence, body: string) =>
      readOrder(body).goal && /^\s*---\n/.test(body) ? '' : block,
    )
    .replace(/\n{3,}/g, '\n\n')
    .trim();
}
