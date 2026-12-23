import type { Approval, Project } from '../../../shared/commandCenter';
import type { PendingAction } from './apiClient';

export interface NeedsYouEntry {
  id: string;
  title: string;
  detail: string;
  at: string;
  /** Asked in chat: by a lead, or a change that waits for a yes. */
  action?: PendingAction;
  approval?: Approval;
}

/** An agent waits before it clicks or types in the Browser plugin. */
const inBrowser = (approval: Approval): boolean => approval.requesterType === 'agent' && approval.requesterName === 'Browser';

/** The one list of what needs a person, over all the projects: releases, money, customers, deletions and what an
 * agent asks to do in the browser.
 * The rest is the agents' work: a blocked task stays on the board, a waiting session in its project, and
 * the other approval requests in the full list below this one. */
export function needsYouEntries(approvals: Approval[], projects: Project[] = [], actions: PendingAction[] = []): NeedsYouEntry[] {
  const projectName = (id?: string | null): string => projects.find((project) => project.id === id)?.name ?? '';
  const line = (...parts: string[]): string => parts.filter(Boolean).join(' · ');
  const waiting = approvals.filter((item) => item.status === 'pending');
  const entry = (approval: Approval, detail: string): NeedsYouEntry => ({ id: approval.id, title: approval.title, detail, at: approval.createdAt, approval });
  return [
    // First, because these are the only ones that do not wait for long.
    ...waiting.filter(inBrowser).map((item) => entry(item, line(item.resource, 'it waits five minutes for you'))),
    ...actions.map((action): NeedsYouEntry => ({
      id: `${action.turnId}:${action.index}`,
      title: action.title,
      detail: line(projectName(action.projectId), action.detail),
      at: action.createdAt,
      action,
    })),
    ...waiting
      .filter((item) => item.type === 'deployment')
      .map((item) => entry(item, line(projectName(item.projectId), 'Release', item.resource, `requested by ${item.requesterName}`))),
  ];
}
