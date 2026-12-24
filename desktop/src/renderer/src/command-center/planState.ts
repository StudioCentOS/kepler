// A plan of the chat, read for a person: its name, how it stands and where it goes in the list.
import type { ChatPlan } from '../../../shared/chatPlans';
import { jobTitle, readOrder } from './planOrders';
import { runIsLive } from './swarmScene';

export type PlanState = 'ready' | 'working' | 'broken' | 'done' | 'failed' | 'stopped';

export const PLAN_LABEL: Record<PlanState, string> = {
  ready: 'Ready to start',
  working: 'At work',
  broken: 'Needs a change',
  done: 'Done',
  failed: 'Not accepted',
  stopped: 'Stopped',
};

export function planState(plan: ChatPlan): PlanState {
  if (!plan.runId) return plan.valid ? 'ready' : 'broken';
  if (plan.tasks.length > 0 && plan.tasks.every((task) => task.status === 'done')) return 'done';
  if (plan.runStatus && runIsLive(plan.runStatus)) return 'working';
  if (plan.runStatus === 'stopped' || plan.runStatus === 'cancelled') return 'stopped';
  return plan.runStatus === 'done' || plan.runStatus === 'succeeded' ? 'done' : 'failed';
}

/** What the plan does, in the words of its first order. */
export function planTitle(plan: ChatPlan): string {
  const goals = plan.orders.map(readOrder).filter((order) => order.goal || order.files.length > 0).map(jobTitle);
  const name = (goals[0] ?? plan.request.split('\n')[0] ?? '').replace(/`/g, '').replace(/[.\s]+$/, '').trim();
  return name || 'A plan without a goal';
}

export interface PlanGroup {
  title: string;
  plans: ChatPlan[];
}

/** What asks for a person first, then what moves, then the past. */
export function planGroups(plans: ChatPlan[]): PlanGroup[] {
  const of = (...states: PlanState[]): ChatPlan[] => plans.filter((plan) => states.includes(planState(plan)));
  return [
    { title: 'At work', plans: of('working') },
    { title: 'Ready to start', plans: of('ready') },
    { title: 'Needs a change', plans: of('broken') },
    { title: 'Finished', plans: of('done', 'failed', 'stopped') },
  ].filter((group) => group.plans.length > 0);
}

export const planDone = (plan: ChatPlan): number => plan.tasks.filter((task) => task.status === 'done').length;
