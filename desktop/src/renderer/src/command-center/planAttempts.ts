import { readOrder } from './planOrders';

export interface PlanInThread {
  key: string;
  orders: string[];
  /** The states of its tasks, empty when it was never launched. */
  states: string[];
}

/**
 * Plans on the same files, one after the other because the one before failed, are tries of one job. A
 * plan after work that was accepted is a new job, also on the same files.
 */
export function planAttempts(plans: PlanInThread[]): Map<string, { number: number; of: number }> {
  const tries: PlanInThread[][] = [];
  const open = new Map<string, PlanInThread[]>();
  for (const plan of plans) {
    const files = plan.orders.flatMap((text) => readOrder(text).files).sort().join('\n');
    if (!files) continue;
    const known = open.get(files);
    if (known?.at(-1)?.states.includes('failed')) known.push(plan);
    else {
      const first = [plan];
      open.set(files, first);
      tries.push(first);
    }
  }
  return new Map(tries.flatMap((group) => group.map((plan, index) => [plan.key, { number: index + 1, of: group.length }] as const)));
}
