import type { EngineeringVertical, TeamAssignableAgent, TeamView } from '../../../shared/commandCenter';

export interface TeamChoice {
  leadId: string;
  workerIds: string[];
  reviewerId: string;
}

/**
 * The roster the control plane stores: one lead, the ticked workers, at most one reviewer. Who was in
 * the team before keeps its budget, and a monitor stays a monitor: no screen asks about either.
 */
export function teamMembers(
  choice: TeamChoice,
  agents: TeamAssignableAgent[],
  verticals: EngineeringVertical[],
  before: TeamView['members'] = [],
): TeamView['members'] {
  const was = new Map(before.map((m) => [m.agent_id, m]));
  const vertical = (id: string): string => {
    const name = agents.find((a) => a.id === id)?.name;
    return verticals.find((v) => v.name === name)?.id ?? '';
  };
  const member = (agentId: string, role: TeamView['members'][number]['role']) => ({
    agent_id: agentId,
    role,
    vertical: vertical(agentId),
    budget_limit_cents: was.get(agentId)?.budget_limit_cents ?? null,
  });
  return [
    member(choice.leadId, 'coordinator'),
    ...choice.workerIds.filter((id) => id !== choice.leadId && id !== choice.reviewerId).map((id) => member(id, was.get(id)?.role === 'monitor' ? 'monitor' : 'worker')),
    ...(choice.reviewerId && choice.reviewerId !== choice.leadId ? [member(choice.reviewerId, 'reviewer')] : []),
  ];
}
