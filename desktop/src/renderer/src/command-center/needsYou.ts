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

/** The one list of what needs a person, over all the projects: releases, money, customers and deletions.
 * The rest is the agents' work: a blocked task stays on the board, a waiting session in its project, and
 * the other approval requests in the full list below this one. */
export function needsYouEntries(approvals: Approval[], projects: Project[] = [], actions: PendingAction[] = []): NeedsYouEntry[] {
  const projectName = (id?: string | null): string => projects.find((project) => project.id === id)?.name ?? '';
  const line = (...parts: string[]): string => parts.filter(Boolean).join(' · ');
  return [
    ...actions.map((action): NeedsYouEntry => ({
      id: `${action.turnId}:${action.index}`,
      title: action.title,
      detail: line(projectName(action.projectId), action.detail),
      at: action.createdAt,
      action,
    })),
    ...approvals.filter((item) => item.status === 'pending' && item.type === 'deployment').map((approval): NeedsYouEntry => ({
      id: approval.id,
      title: approval.title,
      detail: line(projectName(approval.projectId), 'Release', approval.resource, `requested by ${approval.requesterName}`),
      at: approval.createdAt,
      approval,
    })),
  ];
}
