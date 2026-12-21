import { compareReleaseVersions, releaseVersion, workspaceAppImageNames } from '../shared/workspaceTools';
import { execFile } from 'node:child_process';
import { constants } from 'node:fs';
import { chmod, copyFile, lstat, mkdtemp, realpath, rename, rm } from 'node:fs/promises';
import { homedir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { promisify } from 'node:util';
import { app, BrowserWindow } from 'electron';
import { ipcHandle } from './guard';

const execute = promisify(execFile);

function launcherAppImage() {
  return join(homedir(), '.local', 'share', 'kepler', 'Kepler.AppImage');
}

export function canReplaceLauncherAppImage() {
  return app.isPackaged && process.platform === 'linux' && process.arch === 'x64' &&
    Boolean(process.env.APPIMAGE && resolve(process.env.APPIMAGE) === launcherAppImage());
}

export function registerVerifiedAppImageUpdate(isMain: (window: BrowserWindow | null) => boolean) {
  let updating = false;
  let restartRequired = false;
  ipcHandle('workspace-update:install', async ({ sender }, input: unknown) => {
    if (!isMain(BrowserWindow.fromWebContents(sender))) throw new Error('Open the Kepler main window to update.');
    if (restartRequired) throw new Error('Restart Kepler to use the update already installed.');
    if (updating) throw new Error('An update is already running.');
    if (typeof input !== 'string' || input.length > 40) throw new Error('Invalid Kepler version.');
    const current = releaseVersion(app.getVersion());
    const next = releaseVersion(input);
    if (!current || !next || compareReleaseVersions(next, current) <= 0 ||
      (current[3] === Infinity && next[3] !== Infinity)) throw new Error('Select a newer release on this channel.');

    const target = launcherAppImage();
    if (!canReplaceLauncherAppImage()) {
      throw new Error('Automatic replacement is available for the per-user Kepler AppImage. Update Arch packages through pacman.');
    }

    updating = true;
    let staging: string | undefined;
    try {
      const previous = await lstat(target);
      if (!previous.isFile() || await realpath(target) !== target || previous.uid !== process.getuid?.()) {
        throw new Error('The launcher AppImage must be a regular file owned by this user.');
      }
      const tag = `v${input}`;
      const env = { ...process.env, GH_HOST: 'github.com', GH_PROMPT_DISABLED: '1' };
      const gh = (args: string[], timeout = 30000) => execute('gh', ['release', ...args, '--repo', 'github.com/autcir/kepler'], {
        env, timeout, maxBuffer: 128 * 1024,
      });
      try {
        await gh(['verify', tag]);
      } catch {
        throw new Error('GitHub CLI could not verify an immutable Kepler release. The installed AppImage was left intact.');
      }
      staging = await mkdtemp(join(dirname(target), '.update-'));
      const names = workspaceAppImageNames(input);
      const { stdout } = await gh(['view', tag, '--json', 'assets']);
      const release = JSON.parse(stdout) as { assets: { name: string }[] };
      const name = names.find((expected) => release.assets.some((asset) => asset.name === expected));
      if (!name) throw new Error('The verified release has no compatible Kepler AppImage.');
      const candidate = join(staging, name);
      await gh(['download', tag, '--pattern', name, '--dir', staging], 180000);
      const downloaded = await lstat(candidate);
      if (!downloaded.isFile() || downloaded.size > 400 * 1024 * 1024) throw new Error('Invalid Kepler AppImage asset.');
      await gh(['verify-asset', tag, candidate]);
      try {
        await execute('gh', [
          'attestation', 'verify', candidate, '--repo', 'autcir/kepler',
          '--signer-workflow', 'autcir/kepler/.github/workflows/release.yml',
          '--source-ref', `refs/tags/${tag}`, '--deny-self-hosted-runners',
        ], { env, timeout: 30000, maxBuffer: 128 * 1024 });
      } catch {
        throw new Error('Could not verify Kepler build provenance. The installed AppImage was left intact.');
      }
      const latest = await lstat(target);
      if (latest.ino !== previous.ino || latest.mtimeMs !== previous.mtimeMs) {
        throw new Error('The installed AppImage changed while verifying the update.');
      }
      await chmod(candidate, 0o755);
      const backup = join(dirname(target), `Kepler.previous-${app.getVersion()}-${Date.now()}.AppImage`);
      await copyFile(target, backup, constants.COPYFILE_EXCL);
      await rename(candidate, target);
      restartRequired = true;
      return { version: input };
    } finally {
      updating = false;
      if (staging) await rm(staging, { recursive: true, force: true }).catch(() => undefined);
    }
  });
}
