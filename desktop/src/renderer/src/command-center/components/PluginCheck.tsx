import { useState, type ReactElement } from 'react';
import { ScanSearch } from 'lucide-react';
import type { Project, ProjectCheck } from '../../../../shared/commandCenter';
import { api } from '../apiClient';
import { StatePill } from './Surface';

/** The plugins that read the files of a project, and what each one looks for. */
export const PROJECT_CHECKS: ReadonlyMap<string, string> = new Map([
  ['openapi-rest-explorer', 'an OpenAPI document (openapi.json or .yaml)'],
  ['sql-schema-inspector', 'an SQL file in a folder of migrations'],
  ['docker-compose-companion', 'a Dockerfile or a compose file'],
  ['aaa-ui-studio', 'a style sheet (.css)'],
]);

function verdict({ files, findings, total }: ProjectCheck, looksFor: string): string {
  if (files.length === 0) return `Git keeps no such file in this project: the check looks for ${looksFor}.`;
  const read = files.length === 1 ? files[0] : `${files.length} files`;
  if (total === 0) return `Read ${read}. Nothing to say.`;
  const shown = findings.length < total ? `, the first ${findings.length} are here` : '';
  return `Read ${read}: ${total} ${total === 1 ? 'thing' : 'things'} to look at${shown}.`;
}

/** Runs the check of a plugin on one project. It reads, and changes nothing. */
export function PluginCheck({ slug, projects }: { slug: string; projects: readonly Project[] }): ReactElement {
  const [projectId, setProjectId] = useState(projects[0]?.id ?? '');
  const [result, setResult] = useState<ProjectCheck | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  const run = (): void => {
    setBusy(true);
    setError('');
    setResult(null);
    api
      .checkProject(projectId, slug)
      .then(setResult, (cause: unknown) => setError(cause instanceof Error ? cause.message : 'The check did not run'))
      .finally(() => setBusy(false));
  };

  return (
    <div>
      <div className="cc-row-title">Check a project</div>
      <div className="kp-check-line">
        <select
          className="cc-select"
          aria-label="Project to check"
          value={projectId}
          disabled={busy}
          onChange={(event) => {
            setProjectId(event.target.value);
            setResult(null);
            setError('');
          }}
        >
          {projects.map((project) => <option key={project.id} value={project.id}>{project.name}</option>)}
        </select>
        <button type="button" className="cc-btn cc-btn-primary" disabled={busy || !projectId} onClick={run}>
          <ScanSearch size={13} aria-hidden="true" /> {busy ? 'Reading…' : 'Check'}
        </button>
      </div>
      {error && <p className="cc-alert" role="alert">{error}</p>}
      {result && <p className="cc-panel-sub" role="status">{verdict(result, PROJECT_CHECKS.get(slug) ?? 'other files')}</p>}
      {result && result.findings.length > 0 && (
        <ul className="kp-check-list">
          {result.findings.map((found, index) => (
            <li key={index}>
              <StatePill state={found.level === 'wrong' ? 'bad' : 'warn'}>{found.level === 'wrong' ? 'Wrong' : 'Careful'}</StatePill>
              <span>{found.message}</span>
              <small>{found.file}:{found.line}</small>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
