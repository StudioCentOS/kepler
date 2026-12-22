#!/usr/bin/env node
// Live proof of the AppImage against a control plane: opens the artifact on a display of its own, signs in
// with the keyboard the way a person does, closes the app, opens it again and checks that it is still
// signed in.
//
// Why not the DevTools Protocol: a packaged build refuses to start with `--remote-debugging-port`
// (guard.ts), because the console would reach the bridge as a signed-in user. So the proof types on the
// display and reads what the app asks of the server, through a proxy that it puts in between. The app gets
// its own home, session bus and keyring, so it never sees the ones of who runs it. The display is an Xvnc
// on 600-799, never :0.
//
//   ./scripts/prove-appimage.mjs Kepler.AppImage http://127.0.0.1:18080
//
// The control plane must let people sign up (KEPLER_ALLOW_SIGNUP=true): each run makes one account, so use
// an instance made for tests. It needs Xvnc, ImageMagick, dbus-run-session and gnome-keyring-daemon.
// Exits 0 only when the app signed in, kept the session in the keyring and used it after the restart.
import { spawn, execFileSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync } from 'node:fs';
import { createServer, request } from 'node:http';
import { connect } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

const [image, server] = [process.argv[2], process.argv[3]];
if (!image || !existsSync(image) || !server?.startsWith('http://')) {
  console.error('Usage: prove-appimage.mjs <AppImage> http://<control plane>');
  process.exit(2);
}

const display = `:${600 + Math.floor(Math.random() * 200)}`;
const rfbPort = 5900 + Math.floor(Math.random() * 99);
const home = mkdtempSync(join(tmpdir(), 'kepler-proof-'));
const kept = join(home, 'config', 'KEPLER', 'session.bin.json');
const screenshots = process.env.KEPLER_PROOF_SHOTS || mkdtempSync(join(tmpdir(), 'kepler-proof-shots-'));
const account = { email: `proof-${randomBytes(6).toString('hex')}@example.test`, password: randomBytes(12).toString('hex') };

const children = [];
const log = [];
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

function launch(command, args, env) {
  // A group of its own: the AppImage, the bus and the keyring all end together.
  const child = spawn(command, args, { env, stdio: ['ignore', 'pipe', 'pipe'], detached: true });
  const keep = (chunk) => {
    log.push(chunk.toString());
    if (log.length > 200) log.shift();
  };
  child.stdout.on('data', keep);
  child.stderr.on('data', keep);
  children.push(child);
  return child;
}

function end(child, signal = 'SIGTERM') {
  try {
    process.kill(-child.pid, signal);
  } catch {
    // already exited
  }
}
process.on('exit', () => {
  for (const child of children.reverse()) end(child, 'SIGKILL');
  rmSync(home, { recursive: true, force: true });
});
process.on('SIGINT', () => process.exit(130));

const magickBinary = existsSync('/usr/bin/magick') ? 'magick' : 'convert';

function shot(name) {
  const file = join(screenshots, name);
  const args = ['-display', display, '-window', 'root', file];
  execFileSync(magickBinary === 'magick' ? 'magick' : 'import', magickBinary === 'magick' ? ['import', ...args] : args, { stdio: 'ignore' });
  return file;
}

/** How much the picture varies: a white, black or plain screen is not a window. */
const detail = (file) =>
  Number(execFileSync(magickBinary, [file, '-colorspace', 'gray', '-format', '%[fx:standard_deviation]', 'info:'], { encoding: 'utf8' }));

async function waitFor(check, timeoutMs, what) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const value = await check();
    if (value) return value;
    await sleep(300);
  }
  throw new Error(`timeout: ${what}. Last lines:\n${log.join('').split('\n').filter(Boolean).slice(-12).join('\n')}`);
}

/** Passes every request on and keeps method, path and answer, never a header or a body. */
const seen = [];
function proxy() {
  const target = new URL(server);
  const listener = createServer((incoming, outgoing) => {
    const signed = Boolean(incoming.headers.authorization);
    const onward = request(
      { host: target.hostname, port: target.port || 80, method: incoming.method, path: incoming.url, headers: { ...incoming.headers, host: target.host } },
      (answer) => {
        seen.push({ call: `${incoming.method} ${incoming.url.split('?')[0]}`, status: answer.statusCode, signed });
        outgoing.writeHead(answer.statusCode, answer.headers);
        answer.pipe(outgoing);
      },
    );
    onward.on('error', () => outgoing.destroy());
    outgoing.on('close', () => onward.destroy());
    incoming.pipe(onward);
  });
  return new Promise((done) => listener.listen(0, '127.0.0.1', () => done(`http://127.0.0.1:${listener.address().port}`)));
}
const asked = (call) => seen.find((entry) => entry.call === call && entry.status === 200);

/** A minimal RFB client: mouse and keyboard on the display, without xdotool. */
async function openRfb(port) {
  const socket = connect(port, '127.0.0.1');
  socket.setNoDelay(true);
  let buffer = Buffer.alloc(0);
  const waiters = [];
  socket.on('data', (chunk) => {
    buffer = Buffer.concat([buffer, chunk]);
    for (let i = waiters.length - 1; i >= 0; i -= 1) {
      if (waiters[i].probe()) waiters.splice(i, 1)[0].resolve();
    }
  });
  const waitForBytes = (n) =>
    new Promise((resolve, reject) => {
      if (buffer.length >= n) return resolve();
      waiters.push({ probe: () => buffer.length >= n, resolve });
      socket.once('error', reject);
    });
  const take = (n) => {
    const out = buffer.subarray(0, n);
    buffer = buffer.subarray(n);
    return out;
  };

  await waitForBytes(12);
  if (!take(12).toString().startsWith('RFB 003.008')) throw new Error('the server does not speak RFB 3.8');
  socket.write('RFB 003.008\n');
  await waitForBytes(1);
  const offered = [...take(take(1)[0])];
  if (!offered.includes(1)) throw new Error(`offered security types: ${offered.join(',')}, None is required`);
  socket.write(Buffer.from([1]));
  await waitForBytes(4);
  if (take(4).readUInt32BE(0) !== 0) throw new Error('RFB authentication refused');
  socket.write(Buffer.from([1]));
  await waitForBytes(24);
  const init = take(24);
  await waitForBytes(init.readUInt32BE(20));
  take(init.readUInt32BE(20));

  const key = async (code, down) => {
    const message = Buffer.alloc(8);
    message[0] = 4;
    message[1] = down ? 1 : 0;
    message.writeUInt32BE(code, 4);
    socket.write(message);
    await sleep(12);
  };
  const click = async (x, y) => {
    for (const mask of [1, 0]) {
      const message = Buffer.alloc(6);
      message[0] = 5;
      message[1] = mask;
      message.writeUInt16BE(x, 2);
      message.writeUInt16BE(y, 4);
      socket.write(message);
      await sleep(50);
    }
  };
  const type = async (text) => {
    for (const char of text) {
      const code = char.codePointAt(0);
      if (code > 0xff) throw new Error(`unmapped character: ${char}`);
      await key(code, true);
      await key(code, false);
    }
  };

  return {
    click,
    type,
    press: async (code) => {
      await key(code, true);
      await key(code, false);
    },
    close: () => socket.end(),
  };
}

const main = async () => {
  const made = await fetch(new URL('/api/v1/auth/register', server), {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(account),
  });
  if (!made.ok) throw new Error(`the control plane did not make the account: ${made.status}`);

  const { WAYLAND_DISPLAY: _wayland, DBUS_SESSION_BUS_ADDRESS: _bus, KEPLER_DESKTOP_CREDENTIAL: _credential, ...rest } = process.env;
  const env = { ...rest, HOME: home, DISPLAY: display, KEPLER_CONTROL_PLANE_URL: await proxy(), APPIMAGE_EXTRACT_AND_RUN: '1' };
  for (const [name, folder] of [['XDG_CONFIG_HOME', 'config'], ['XDG_DATA_HOME', 'share'], ['XDG_CACHE_HOME', 'cache']]) {
    env[name] = join(home, folder);
    mkdirSync(env[name], { mode: 0o700 });
  }
  launch('Xvnc', [display, '-geometry', '1440x900', '-depth', '24', '-SecurityTypes', 'None', '-rfbport', String(rfbPort), '-localhost'], env);
  await sleep(1500);
  const open = () =>
    launch('dbus-run-session', ['--', 'sh', '-c',
      'printf proof | gnome-keyring-daemon --unlock --components=secrets >/dev/null; exec "$0" --no-sandbox --disable-gpu --mute-audio --ozone-platform=x11',
      resolve(image)], env);

  const first = open();
  await waitFor(() => seen.length > 0, 60_000, 'the app never asked the control plane for anything');
  await waitFor(() => detail(shot('1-sign-in.png')) > 0.02, 20_000, 'the window is empty');
  await sleep(1500);
  shot('1-sign-in.png');

  const rfb = await openRfb(rfbPort);
  // The first field has the focus: the pointer only has to be over the window, which has no manager.
  await rfb.type(account.email);
  await rfb.press(0xff09); // Tab
  await rfb.type(account.password);
  await rfb.press(0xff0d); // Return
  await waitFor(() => asked('POST /api/v1/auth/login'), 15_000, 'the sign-in did not reach the control plane');
  await waitFor(() => existsSync(kept), 10_000, 'the session was not kept in the keyring');
  if ((statSync(kept).mode & 0o077) !== 0) throw new Error('others can read the kept session');
  if (Object.keys(JSON.parse(readFileSync(kept, 'utf8'))).join() !== 'v,origin,blob') throw new Error('the kept session has another shape');
  await sleep(2000);
  shot('2-signed-in.png');
  console.log('signed in, session kept in the keyring');
  rfb.close();

  end(first);
  await waitFor(() => first.exitCode !== null || first.signalCode !== null, 15_000, 'the app did not close');
  await sleep(1000);
  seen.length = 0;
  open();
  await waitFor(() => seen.some((entry) => entry.signed && entry.status === 200), 60_000, 'the app did not come back signed in');
  await sleep(4000);
  shot('3-after-restart.png');
  const refused = seen.filter((entry) => entry.status === 401 || entry.call === 'POST /api/v1/auth/login');
  if (refused.length > 0) throw new Error(`the app came back signed out: ${refused[0].call} ${refused[0].status}`);
  console.log(`opened again, still signed in: ${seen.filter((entry) => entry.signed).length} requests with the kept session`);
  console.log(`screenshots: ${screenshots}`);
  console.log('PROOF PASSED');
};

main().then(
  () => process.exit(0),
  (error) => {
    console.error('PROOF FAILED:', error.message);
    for (const entry of seen.slice(-12)) console.error(`  ${entry.status} ${entry.call}`);
    try {
      console.error('screenshot at the failure:', shot('9-failure.png'));
    } catch {
      // the display never opened
    }
    process.exit(1);
  },
);
