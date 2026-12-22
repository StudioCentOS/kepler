import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import type { Project } from '../../../../shared/commandCenter';
import { ProjectsReposView } from './ProjectsReposView';

const project = (id: string, status: string): Project =>
  ({ id, key: id.toUpperCase(), name: `Project ${id}`, status, environment: 'production', memberIds: [], repositoryIds: [] }) as unknown as Project;

function page(projects: Project[]): string {
  return renderToStaticMarkup(
    <ProjectsReposView
      mode="projects"
      projects={projects}
      repositories={[]}
      tasks={[]}
      documents={[]}
      members={[]}
      verticals={[]}
      onRefresh={async () => undefined}
      onToast={() => undefined}
    />,
  );
}

describe('the list of projects', () => {
  it('keeps a project opened a moment ago in the list, before its first run', () => {
    const html = page([project('new', 'active'), project('old', 'archived')]);
    const [listed, archived] = html.split('<details class="kp-past-chats kp-project-archive"');
    expect(listed).toContain('Project new');
    expect(archived).toContain('Project old');
    expect(archived).not.toContain('Project new');
  });
});
