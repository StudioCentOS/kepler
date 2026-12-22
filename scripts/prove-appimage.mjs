#!/usr/bin/env node
// Live proof of the AppImage: opens the artifact on a real display, types into the composer the way a
// person would, and reads the turn the app saved.
//
// Why not the DevTools Protocol: a packaged build refuses to start with `--remote-debugging-port`
// (guard.ts), because the console would reach the bridge as a signed-in user. So the proof uses what
// a person uses, mouse and keyboard on the display, and checks the app's database. The display is an
// Xvnc on 600-899, never :0.
//
//   GEMINI_API_KEY=... ./scripts/prove-appimage.mjs Kepler.AppImage
//
// Exits 0 only if the database shows a non-empty assistant turn after ours. "Not Found", no provider,
// a blank screen or a timeout are failures: a script that cannot tell these apart would call a broken
// artifact a success.
import { spawn, execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync } from 'node:fs';
import { connect } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const image = process.argv[2];
if (!image || !existsSync(image)) {
  console.error('Usage: prove-appimage.mjs <AppImage> [turn text]');
  process.exit(2);
}
if (!process.env.GEMINI_API_KEY?.trim()) {
  console.error('GEMINI_API_KEY is missing: pass it through the environment, not a file.');
  process.exit(2);
}

const prompt = process.argv[3] || 'Answer in one sentence: what is 17 times 3?';
const display = `:${600 + Math.floor(Math.random() * 200)}`;
const rfbPort = 5900 + Math.floor(Math.random() * 99);
const profile = mkdtempSync(join(tmpdir(), 'kepler-proof-'));
const stateFile = join(profile, 'command-center.json');
const database = join(profile, 'command-center.sqlite');
const screenshots = process.env.KEPLER_PROOF_SHOTS || profile;

const children = [];
const log = [];
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function launch(command, args, extraEnv = {}) {
  const child = spawn(command, args, { env: { ...process.env, ...extraEnv }, stdio: ['ignore', 'pipe', 'pipe'] });
  const keep = (chunk) => {
    log.push(chunk.toString());
    if (log.length > 800) log.shift();
  };
  child.stdout.on('data', keep);
  child.stderr.on('data', keep);
  children.push(child);
  return child;
}

function cleanup() {
  for (const child of children.reverse()) {
    try {
      child.kill('SIGTERM');
    } catch {
      // already exited
    }
  }
}
process.on('exit', cleanup);
process.on('SIGINT', () => {
  cleanup();
  process.exit(130);
});

const magickBinary = existsSync('/usr/bin/magick') ? 'magick' : 'convert';
const magick = (args) => execFileSync(magickBinary, args, { maxBuffer: 64 * 1024 * 1024 });
const magickText = (args) => execFileSync(magickBinary, args, { encoding: 'utf8', maxBuffer: 8 * 1024 * 1024 });

function shot(name) {
  try {
    const file = join(screenshots, name);
    execFileSync(magickBinary, ['import', '-display', display, '-window', 'root', file], { stdio: 'ignore' });
    return file;
  } catch {
    return undefined;
  }
}

/** Mean pixel: a white or black screen is not a window. */
function looksPainted(file) {
  if (!file || !existsSync(file)) return false;
  try {
    const value = Number(magickText([file, '-format', '%[fx:mean]', 'info:']).trim());
    return Number.isFinite(value) && value > 0.01;
  } catch {
    return false;
  }
}

/** The window rectangle: the pixels that are not the black of the background. */
function windowBox(file) {
  const [width, height] = magickText([file, '-format', '%w %h', 'info:']).trim().split(/\s+/).map(Number);
  const pixels = magick([file, '-colorspace', 'gray', '-depth', '8', 'gray:-']);
  if (pixels.length < width * height) throw new Error('screenshot shorter than expected');
  let minX = width;
  let minY = height;
  let maxX = -1;
  let maxY = -1;
  for (let y = 0; y < height; y += 1) {
    for (let x = 0; x < width; x += 1) {
      if (pixels[y * width + x] > 16) {
        if (x < minX) minX = x;
        if (x > maxX) maxX = x;
        if (y < minY) minY = y;
        if (y > maxY) maxY = y;
      }
    }
  }
  if (maxX < 0) throw new Error('screenshot is entirely black');
  return { width: maxX - minX + 1, height: maxY - minY + 1, x: minX, y: minY };
}

function turns() {
  if (!existsSync(database)) return [];
  try {
    const out = execFileSync(
      'sqlite3',
      ['-noheader', '-separator', '\u241f', database, 'select role, content from brain_stream_turns order by created_at asc'],
      { encoding: 'utf8' },
    );
    return out
      .split('\n')
      .filter(Boolean)
      .map((line) => {
        const [role, ...rest] = line.split('\u241f');
        return { role, content: rest.join('\u241f') };
      });
  } catch {
    return [];
  }
}

async function waitFor(check, timeoutMs, what) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    // No catch: a check that reports "the app answered with an error" must stop the proof at once, not be
    // retried for three minutes.
    const value = await check();
    if (value) return value;
    await sleep(500);
  }
  const tail = log.join('').split('\n').filter(Boolean).slice(-12).join('\n');
  throw new Error(`Timeout (${what}). Last lines:\n${tail}`);
}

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
    send: async () => {
      await key(0xffe3, true); // Control_L
      await key(0xff0d, true); // Return
      await key(0xff0d, false);
      await key(0xffe3, false);
    },
    close: () => socket.end(),
  };
}

const main = async () => {
  console.log(`display ${display}, profile ${profile}`);
  launch('Xvnc', [display, '-geometry', '1600x1000', '-depth', '24', '-SecurityTypes', 'None', '-rfbport', String(rfbPort), '-localhost'], {
    WAYLAND_DISPLAY: '',
  });
  await sleep(2500);

  launch(
    image,
    ['--no-sandbox', '--disable-gpu', '--mute-audio', '--ozone-platform=x11', `--user-data-dir=${profile}`],
    { DISPLAY: display, WAYLAND_DISPLAY: '', AUTCIR_STATE_FILE: stateFile, ELECTRON_ENABLE_LOGGING: '1' },
  );

  // The window is alive once the app has opened its database and the screen is not empty.
  await waitFor(() => existsSync(database), 90_000, 'the app did not open its database');
  await sleep(3000);
  const before = shot('1-start.png');
  if (!looksPainted(before)) throw new Error('the window is black or white: the app drew nothing');
  console.log('window drawn:', before);

  const rfb = await openRfb(rfbPort);
  // The composer sits in the middle of the conversation column, below the thread. The point is computed
  // on the real window rectangle, which changes with the screen and the app zoom.
  const box = windowBox(before);
  const spot = { x: box.x + Math.round(box.width * 0.4), y: box.y + Math.round(box.height * 0.52) };
  console.log(`window ${box.width}x${box.height}+${box.x}+${box.y}, clicking ${spot.x},${spot.y}`);
  await rfb.click(spot.x, spot.y);
  await sleep(300);
  await rfb.type(prompt);
  await sleep(400);
  const typed = shot('2-typed.png');
  if (!looksPainted(typed)) throw new Error('the window disappeared after typing');
  // If the text never reached the composer the screen is unchanged: stop here instead of waiting three
  // minutes for an answer that will not come.
  const difference = Number(
    magickText([before, typed, '-compose', 'difference', '-composite', '-colorspace', 'gray', '-format', '%[fx:mean]', 'info:']).trim(),
  );
  console.log(`difference between the screen before and after typing: ${difference}`);
  if (Number.isFinite(difference) && difference < 0.0005) {
    throw new Error('the text did not reach the composer: the click missed');
  }
  await rfb.send();
  console.log('turn sent, waiting for the answer in the database');

  const answer = await waitFor(() => {
    const all = turns();
    const user = all.findIndex((turn) => turn.role === 'user' && turn.content.includes(prompt.slice(0, 20)));
    if (user < 0) return null;
    const reply = all.slice(user + 1).find((turn) => turn.role === 'assistant');
    if (!reply) return null;
    const text = reply.content.trim();
    if (/^Not Found$/i.test(text) || /No live LLM provider/i.test(text)) {
      throw new Error(`the app answered with an error instead of a model: ${text}`);
    }
    return text.length > 2 ? text : null;
  }, 180_000, 'no model answer within 180 s');

  const after = shot('3-answer.png');
  console.log('\n--- answer read from the app database ---');
  console.log(answer.slice(0, 600));
  console.log('--- end ---');
  console.log('screenshot with the answer:', after || 'not saved');
  rfb.close();
  console.log('PROOF PASSED');
};

main().then(
  () => process.exit(0),
  (error) => {
    const fail = shot('9-failure.png');
    console.error('PROOF FAILED:', error.message);
    if (fail) console.error('screenshot at the failure:', fail);
    process.exit(1);
  },
);
