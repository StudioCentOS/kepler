import { compareReleaseVersions, releaseVersion, workspaceAppImageNames } from '../shared/workspaceTools';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { redactSecrets } from './securityHelpers';

const execute = promisify(execFile);
const repository = /^[A-Za-z0-9][A-Za-z0-9-]{0,38}\/[A-Za-z0-9._-]{1,100}$/;
const container = /^[a-f0-9]{12,64}$/;
class InvalidInput extends Error {}
function validate(value: unknown, pattern: RegExp): string {
  if (typeof value !== 'string' || !pattern.test(value)) throw new InvalidInput();
  return value;
}

async function gh(args: string[]) {
  const { stdout } = await execute('gh', args, {
    timeout: 10000, maxBuffer: 512 * 1024, env: { ...process.env, GH_PROMPT_DISABLED: '1', GH_HOST: 'github.com' },
  });
  return JSON.parse(stdout) as unknown;
}

export async function localDockerInvocation(args: string[]) {
  const env = { ...process.env };
  const hostOverride = env.DOCKER_CONTEXT ? undefined : env.DOCKER_HOST;
  const host = hostOverride ?? (await execute('docker', ['context', 'inspect', '--format', '{{.Endpoints.docker.Host}}'], {
    env, timeout: 4000, maxBuffer: 8192,
  })).stdout.trim();
  if (!/^unix:\/\/\/[^\r\n]+$|^npipe:\/\/\/\/\.\/pipe\/[^\r\n]+$/.test(host)) {
    throw new Error('Select a local Docker socket in Docker CLI.');
  }
  delete env.DOCKER_CONTEXT;
  delete env.DOCKER_HOST;
  return { args: ['--host', host, ...args], env };
}

async function docker(args: string[]) {
  const invocation = await localDockerInvocation(args);
  return execute('docker', invocation.args, { env: invocation.env, timeout: 18000, maxBuffer: 512 * 1024 });
}

async function updates(currentVersion: string, autoInstallSupported: boolean) {
  const current = releaseVersion(currentVersion);
  if (!current || process.platform !== 'linux' || process.arch !== 'x64') {
    throw new Error('The update check is available in Linux x86_64 builds.');
  }
  const response = await fetch('https://api.github.com/repos/autcir/kepler/releases?per_page=30', {
    headers: { Accept: 'application/vnd.github+json' }, redirect: 'error', signal: AbortSignal.timeout(8000),
  });
  if (!response.ok) throw new Error(`GitHub returned HTTP ${response.status} while checking releases.`);
  const value: unknown = await response.json();
  if (!Array.isArray(value)) throw new Error('GitHub returned an unexpected release list.');
  const candidates = value.flatMap((release) => {
    if (!release || typeof release.tag_name !== 'string' || !release.tag_name.startsWith('v') ||
      release.draft !== false || !Array.isArray(release.assets) ||
      (release.prerelease && current[3] === Infinity)) return [];
    const version = release.tag_name.slice(1);
    const comparable = releaseVersion(version);
    return comparable && release.assets.some((asset: { name?: string; state?: string }) =>
      workspaceAppImageNames(version).includes(asset?.name ?? '') && asset.state === 'uploaded')
      ? [{ version, comparable, immutable: release.immutable === true }] : [];
  }).sort((a, b) => compareReleaseVersions(b.comparable, a.comparable));
  const first = candidates[0];
  const update = first && compareReleaseVersions(first.comparable, current) > 0
    ? { version: first.version, url: `https://github.com/autcir/kepler/releases/tag/v${first.version}`, verifiedInstallationAvailable: first.immutable } : undefined;
  return { current: currentVersion, autoInstallSupported, update };
}

async function github(repo: unknown) {
  const slug = validate(repo, repository);
  const view = await gh(['repo', 'view', slug, '--json', 'nameWithOwner,url,description,hasIssuesEnabled']) as { hasIssuesEnabled: boolean };
  const [pulls, issues, runs] = await Promise.all([
    gh(['pr', 'list', '-R', slug, '--state', 'all', '--limit', '15', '--json', 'number,title,state,url']),
    view.hasIssuesEnabled ? gh(['issue', 'list', '-R', slug, '--state', 'all', '--limit', '15', '--json', 'number,title,state,url']) : [],
    gh(['run', 'list', '-R', slug, '--limit', '15', '--json', 'displayTitle,status,conclusion,url']),
  ]);
  return { repository: view, pulls, issues, runs };
}

async function dockerTool(method: string, id: string | undefined, action: string | undefined): Promise<unknown> {
  if (!id) {
    const { stdout } = await docker(['container', 'ls', '--all', '--last', '100', '--format', 'json']);
    return { containers: stdout.split(/\r?\n/).filter(Boolean).map((entry) => JSON.parse(entry) as unknown) };
  }
  validate(id, container);
  if (method === 'GET') {
    const { stdout, stderr } = await docker(['container', 'logs', '--tail', '150', id]);
    return { logs: redactSecrets([stdout, stderr].filter(Boolean).join('\n')) };
  }
  await docker(['container', validate(action, /^(start|stop)$/), id]);
  return undefined;
}

export interface WorkspaceApp { version: string; autoInstallSupported: boolean }

/**
 * Answers `/desktop/tools/*` inside the main process. These calls read the machine of the person, so they
 * never go to a control plane, which may run somewhere else.
 */
export async function answerWorkspaceTool(app: WorkspaceApp, method: string, path: string): Promise<{ status: number; text: string }> {
  const { pathname, searchParams } = new URL(path, 'http://desktop');
  const [tool, id, action, ...rest] = pathname.replace(/^\/desktop\/tools\//, '').split('/');
  const route = `${method} ${[tool, id && ':id', action && (action === 'logs' ? 'logs' : ':action')].filter(Boolean).join('/')}`;
  try {
    if (!rest.length) {
      if (route === 'GET updates') return answer(await updates(app.version, app.autoInstallSupported));
      if (route === 'GET github') return answer(await github(searchParams.get('repo')));
      if (['GET docker', 'GET docker/:id/logs', 'POST docker/:id/:action'].includes(route)) return answer(await dockerTool(method, id, action));
    }
    return { status: 404, text: JSON.stringify({ error: 'This tool does not exist.' }) };
  } catch (error) {
    if (error instanceof InvalidInput) return { status: 400, text: JSON.stringify({ error: 'Invalid repository, container or action.' }) };
    const failure = error as { stderr?: string; code?: string; message?: string };
    const message = failure.code === 'ENOENT' ? 'Install GitHub CLI or Docker CLI to use this tool.' :
      failure.stderr?.trim() || failure.message || 'The workspace tool failed.';
    return { status: 502, text: JSON.stringify({ error: redactSecrets(message).slice(0, 1000) }) };
  }
}

const answer = (value: unknown) => value === undefined ? { status: 204, text: '' } : { status: 200, text: JSON.stringify(value) };
