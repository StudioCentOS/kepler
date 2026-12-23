// @vitest-environment node
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, join } from 'node:path';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { answerWorkspaceTool } from './workspaceTools';

const app = { version: '0.7.0', autoInstallSupported: false };
const id = 'a'.repeat(12);
const before = { ...process.env };
let bin: string;
const ask = async (method: string, path: string) => {
  const { status, text } = await answerWorkspaceTool(app, method, path);
  return { status, body: text ? JSON.parse(text) as Record<string, unknown> : null };
};

/** Two programs that say what they were asked, in place of Docker and GitHub CLI. */
describe.skipIf(process.platform === 'win32')('the tools of this computer', () => {
  beforeAll(() => {
    bin = mkdtempSync(join(tmpdir(), 'kepler-tools-'));
    const docker = `case "$*" in
      *"container ls"*) echo '{"ID":"${id}","Names":"web"}';;
      *"container logs"*) echo "GITHUB_TOKEN=ghp_${'x'.repeat(36)}"; echo "started $*";;
      *"container stop"*) ;;
      *) echo "asked $*" >&2; exit 1;;
    esac`;
    const gh = `case "$1" in
      repo) echo '{"nameWithOwner":"a/b","url":"https://github.com/a/b","hasIssuesEnabled":false}';;
      issue) echo "no issues here" >&2; exit 1;;
      *) echo '[]';;
    esac`;
    for (const [name, body] of [['docker', docker], ['gh', gh]]) {
      writeFileSync(join(bin, name!), `#!/bin/sh\n${body}\n`);
      chmodSync(join(bin, name!), 0o755);
    }
    process.env.PATH = bin + delimiter + process.env.PATH;
    process.env.DOCKER_HOST = 'unix:///run/docker.sock';
    delete process.env.DOCKER_CONTEXT;
  });
  afterAll(() => {
    process.env = before;
    rmSync(bin, { recursive: true });
  });

  it('lists containers, reads a log without its secrets, stops one', async () => {
    expect(await ask('GET', '/desktop/tools/docker')).toEqual({ status: 200, body: { containers: [{ ID: id, Names: 'web' }] } });
    const log = await ask('GET', `/desktop/tools/docker/${id}/logs`);
    expect(log.status).toBe(200);
    expect(log.body?.logs).toContain('--host unix:///run/docker.sock container logs --tail 150');
    expect(log.body?.logs).not.toContain('ghp_x');
    expect(await ask('POST', `/desktop/tools/docker/${id}/stop`)).toEqual({ status: 204, body: null });
  });

  it('refuses a name that is not a container, another action and a path that does not exist', async () => {
    expect((await ask('GET', '/desktop/tools/docker/--help/logs')).status).toBe(400);
    expect((await ask('POST', `/desktop/tools/docker/${id}/rm`)).status).toBe(400);
    expect((await ask('GET', '/desktop/tools/github?repo=--web')).status).toBe(400);
    expect((await ask('POST', '/desktop/tools/docker')).status).toBe(404);
    expect((await ask('DELETE', `/desktop/tools/docker/${id}/stop`)).status).toBe(404);
    expect((await ask('GET', `/desktop/tools/docker/${id}/logs/more`)).status).toBe(404);
    expect((await ask('GET', '/desktop/tools')).status).toBe(404);
  });

  it('never talks to a Docker of another machine', async () => {
    process.env.DOCKER_HOST = 'tcp://198.51.100.7:2375';
    const answer = await ask('GET', '/desktop/tools/docker');
    process.env.DOCKER_HOST = 'unix:///run/docker.sock';
    expect(answer).toEqual({ status: 502, body: { error: 'Select a local Docker socket in Docker CLI.' } });
  });

  it('reads a repository whose issues are off', async () => {
    const { status, body } = await ask('GET', '/desktop/tools/github?repo=a%2Fb');
    expect(status).toBe(200);
    expect(body).toMatchObject({ repository: { nameWithOwner: 'a/b' }, pulls: [], issues: [], runs: [] });
  });
});
