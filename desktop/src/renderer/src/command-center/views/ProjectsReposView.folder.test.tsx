// @vitest-environment jsdom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { Project } from '../../../../shared/commandCenter';
import { ProjectsReposView } from './ProjectsReposView';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const alpha = { id: 'alpha', key: 'ALPH', name: 'Alpha', status: 'active', environment: 'production', memberIds: [], repositoryIds: [] } as unknown as Project;

afterEach(() => {
  vi.unstubAllGlobals();
  document.body.innerHTML = '';
});

describe('a folder for a project', () => {
  it('opens the list of folders when Attach a folder is pressed in the project', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => new Response(JSON.stringify({ path: '/work', parent: null, folders: [] }), { status: 200, headers: { 'content-type': 'application/json' } })));
    // jsdom has the element but not its methods.
    HTMLDialogElement.prototype.showModal ??= function showModal(this: HTMLDialogElement) { this.open = true; };
    HTMLDialogElement.prototype.close ??= function close(this: HTMLDialogElement) { this.open = false; };
    const host = document.body.appendChild(document.createElement('div'));
    const root = createRoot(host);
    await act(async () =>
      root.render(
        <ProjectsReposView mode="projects" projects={[alpha]} repositories={[]} tasks={[]} documents={[]} members={[]} verticals={[]} onRefresh={async () => undefined} onToast={() => undefined} />,
      ),
    );
    const attach = [...host.querySelectorAll('button')].find((button) => button.textContent?.includes('Attach a folder'));
    await act(async () => attach?.click());
    expect(document.body.textContent).toContain('Folder of the project');
    await act(async () => root.unmount());
  });
});
