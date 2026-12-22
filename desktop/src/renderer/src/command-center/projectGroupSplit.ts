// Which sidebar project groups are shown as projects and which go under "Archived and linked".
export interface ProjectGroupLike {
  id: string;
  projectId?: string | null;
}

/**
 * A project is listed unless it was archived (the one in focus always is). It used to need a run too, so a
 * project created a minute ago landed under Archived and linked, next to repositories that are only attached.
 */
export function splitProjectGroups<G extends ProjectGroupLike>(
  groups: G[],
  archivedProjectIds: ReadonlySet<string>,
  focusedProjectId: string | null | undefined,
): { active: G[]; archived: G[] } {
  const active = groups.filter(
    (group) => !group.projectId || !archivedProjectIds.has(group.projectId) || group.projectId === focusedProjectId,
  );
  const archived = groups.filter((group) => Boolean(group.projectId) && !active.includes(group));
  return { active, archived };
}

/** The same rule for the list of projects: a project without a run is still a project. */
export function splitProjects<P extends { id: string; status: string }>(
  projects: P[],
  focusedProjectId: string | null | undefined,
): { active: P[]; archived: P[] } {
  const archived = projects.filter((project) => project.status === 'archived' && project.id !== focusedProjectId);
  return { active: projects.filter((project) => !archived.includes(project)), archived };
}
