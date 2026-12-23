import { compareReleaseVersions, releaseVersion, workspaceAppImageNames } from '../shared/workspaceTools';
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { Router } from 'express';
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

export function workspaceToolsRouter(currentVersion = '', autoInstallSupported = false): Router {
  const router = Router();
  router.use('/desktop/tools', (_req, res, next) => {
    res.setHeader('Cache-Control', 'no-store');
    next();
  });

  router.get('/desktop/tools/updates', async (_req, res) => {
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
    res.json({ current: currentVersion, autoInstallSupported, update });
  });

  router.get('/desktop/tools/github', async (req, res) => {
    const slug = validate(req.query.repo, repository);
    const repo = await gh(['repo', 'view', slug, '--json', 'nameWithOwner,url,description,hasIssuesEnabled']) as { hasIssuesEnabled: boolean };
    const [pulls, issues, runs] = await Promise.all([
      gh(['pr', 'list', '-R', slug, '--state', 'all', '--limit', '15', '--json', 'number,title,state,url']),
      repo.hasIssuesEnabled ? gh(['issue', 'list', '-R', slug, '--state', 'all', '--limit', '15', '--json', 'number,title,state,url']) : [],
      gh(['run', 'list', '-R', slug, '--limit', '15', '--json', 'displayTitle,status,conclusion,url']),
    ]);
    res.json({ repository: repo, pulls, issues, runs });
  });

  router.get('/desktop/tools/docker', async (_req, res) => {
    const { stdout } = await docker(['container', 'ls', '--all', '--last', '100', '--format', 'json']);
    res.json({ containers: stdout.split(/\r?\n/).filter(Boolean).map((entry) => JSON.parse(entry) as unknown) });
  });

  router.get('/desktop/tools/docker/:id/logs', async (req, res) => {
    const id = validate(req.params.id, container);
    const { stdout, stderr } = await docker(['container', 'logs', '--tail', '150', id]);
    res.json({ logs: redactSecrets([stdout, stderr].filter(Boolean).join('\n')) });
  });

  router.post('/desktop/tools/docker/:id/:action', async (req, res) => {
    const id = validate(req.params.id, container);
    const action = validate(req.params.action, /^(start|stop)$/);
    await docker(['container', action, id]);
    res.sendStatus(204);
  });

  router.use('/desktop/tools', (error: unknown, _req: unknown, res: import('express').Response, _next: unknown) => {
    if (error instanceof InvalidInput) {
      res.status(400).json({ error: 'Invalid repository, container or action.' });
      return;
    }
    const failure = error as { stderr?: string; code?: string; message?: string };
    const message = failure.code === 'ENOENT' ? 'Install GitHub CLI or Docker CLI to use this tool.' :
      failure.stderr?.trim() || failure.message || 'The workspace tool failed.';
    res.status(502).json({ error: redactSecrets(message).slice(0, 1000) });
  });
  return router;
}
