import * as THREE from "three";
import { FONT, brass, canvasTexture, createKit, metal } from "./kit.js";

/*
  A brass orrery on a table. The sun is the main branch. A planet is an order: it goes round on an orbit of its
  own, over the four parts of the dial, stops in front of the person and enters the sun only with their yes.
*/
export const STATIONS = {
  orrery: { from: [0.15, 1.72, 1.72], at: [0, 0.98, 0], fov: 38, side: 0.2 },
  orbits: { from: [0.75, 1.5, 0.95], at: [0.02, 0.96, 0], fov: 42, side: 0.2 },
  sun: { from: [-0.1, 1.24, 1.12], at: [0.0, 1.03, 0.0], fov: 38, side: 0.2 },
};

const TABLE = 0.76;
const DIAL = 0.055;
const SUN = 0.34;
const TURN = Math.PI * 2;
/** Where on the dial an order stands: 0 is in front of the person and it goes round to the right. */
const PLACES = { idle: 0.09, run: 0.27, checks: 0.5, review: 0.73, wait: 0.985, merged: 0.985, discarded: 1.09 };
const PLANETS = [
  { orbit: 0.2, size: 0.03, low: 0.03, colour: "#c9683c", band: "#e8a477" },
  { orbit: 0.29, size: 0.04, low: 0.0, colour: "#4a53c9", band: "#aab1ff" },
  { orbit: 0.38, size: 0.034, low: -0.03, colour: "#2f8f83", band: "#a5e0cf" },
];

/** Letters that follow the rim of the dial and are read from the front. */
const around = (g, text, middle, radius, size, colour) => {
  g.font = `600 ${size}px ${FONT}`;
  g.fillStyle = colour;
  g.textAlign = "center";
  const wide = [...text].map((letter) => g.measureText(letter).width + size * 0.09);
  let at = middle - wide.reduce((sum, w) => sum + w, 0) / radius / 2;
  [...text].forEach((letter, i) => {
    at += wide[i] / radius / 2;
    g.save();
    g.translate(Math.sin(at) * radius, Math.cos(at) * radius);
    g.rotate(-at);
    g.fillText(letter, 0, size * 0.34);
    g.restore();
    at += wide[i] / radius / 2;
  });
};

const dialFace = () => canvasTexture(2048, 2048, (g, w) => {
  const plate = g.createRadialGradient(w / 2, w / 2, 0, w / 2, w / 2, w / 2);
  plate.addColorStop(0, "#8f6a30");
  plate.addColorStop(0.7, "#b98d47");
  plate.addColorStop(1, "#9c7436");
  g.fillStyle = plate;
  g.fillRect(0, 0, w, w);
  g.translate(w / 2, w / 2);
  g.strokeStyle = "rgba(40,24,6,.72)";
  const ring = (r, thick) => {
    g.lineWidth = thick;
    g.beginPath();
    g.arc(0, 0, r, 0, TURN);
    g.stroke();
  };
  for (const [r, t] of [[1000, 8], [930, 4], [760, 4]]) ring(r, t);
  for (const { orbit } of PLANETS) ring((orbit / 0.46) * 1024, 5);
  for (let i = 0; i < 180; i++) {
    const a = (i / 180) * TURN;
    const long = i % 45 === 23 ? 0 : i % 5 ? 26 : 48;
    g.lineWidth = i % 5 ? 3 : 5;
    g.beginPath();
    g.moveTo(Math.sin(a) * 1000, Math.cos(a) * 1000);
    g.lineTo(Math.sin(a) * (1000 - long), Math.cos(a) * (1000 - long));
    g.stroke();
  }
  for (const part of [0.125, 0.375, 0.625, 0.875]) {
    const a = part * TURN;
    g.lineWidth = 5;
    g.beginPath();
    g.moveTo(Math.sin(a) * 930, Math.cos(a) * 930);
    g.lineTo(Math.sin(a) * 330, Math.cos(a) * 330);
    g.stroke();
  }
  around(g, "WORKTREE", TURN * 0.25, 895, 84, "#241503");
  around(g, "CHECKS", TURN * 0.5, 895, 84, "#241503");
  around(g, "REVIEW", TURN * 0.75, 895, 84, "#241503");
  around(g, "YOU", 0, 895, 84, "#241503");
});

/** Grains of light, brighter in the middle of each: a flat disc would look like a lamp. */
const sunSkin = () => canvasTexture(1024, 512, (g, w, h) => {
  g.fillStyle = "#e8871f";
  g.fillRect(0, 0, w, h);
  for (let i = 0; i < 900; i++) {
    // A fixed scatter: the photograph and the room show the same sun.
    const x = (i * 377.7) % w;
    const y = (i * 91.3 + (i % 7) * 29) % h;
    const size = 14 + ((i * 13) % 26);
    const grain = g.createRadialGradient(x, y, 0, x, y, size);
    grain.addColorStop(0, i % 3 ? "rgba(255,205,110,.34)" : "rgba(196,84,12,.34)");
    grain.addColorStop(1, "rgba(255,190,90,0)");
    g.fillStyle = grain;
    g.fillRect(x - size, y - size, size * 2, size * 2);
  }
});

const planetSkin = ({ colour, band }) => canvasTexture(512, 256, (g, w, h) => {
  g.fillStyle = colour;
  g.fillRect(0, 0, w, h);
  g.fillStyle = band;
  for (let i = 0; i < 9; i++) {
    g.globalAlpha = 0.12 + (i % 3) * 0.12;
    const y = 22 + i * 26;
    g.beginPath();
    g.moveTo(0, y);
    for (let x = 0; x <= w; x += 16) g.lineTo(x, y + Math.sin((x / w) * TURN * (1 + (i % 3)) + i) * 6);
    for (let x = w; x >= 0; x -= 16) g.lineTo(x, y + 9 + (i % 4) * 3 + Math.sin((x / w) * TURN * (1 + (i % 3)) + i) * 6);
    g.fill();
  }
});

/** The page of a notebook: an ellipse, its two foci and equal areas, the law the product is named after. */
const notebook = () => canvasTexture(1024, 720, (g, w, h) => {
  g.fillStyle = "#d8ccb0";
  g.fillRect(0, 0, w, h);
  g.fillStyle = "rgba(60,40,16,.16)";
  g.fillRect(w / 2 - 3, 0, 6, h);
  g.strokeStyle = g.fillStyle = "#33260f";
  g.lineWidth = 4;
  const [cx, cy, a, b] = [270, 350, 205, 150];
  const c = Math.sqrt(a * a - b * b);
  g.beginPath();
  g.ellipse(cx, cy, a, b, 0, 0, TURN);
  g.stroke();
  g.globalAlpha = 0.28;
  for (const [from, to] of [[-0.24, 0.24], [2.72, 3.56]]) {
    g.beginPath();
    g.moveTo(cx + c, cy);
    g.ellipse(cx, cy, a, b, 0, from, to);
    g.fill();
  }
  g.globalAlpha = 1;
  g.beginPath();
  g.arc(cx + c, cy, 11, 0, TURN);
  g.fill();
  g.lineWidth = 3;
  for (let i = 0; i < 9; i++) {
    g.beginPath();
    g.moveTo(580, 150 + i * 50);
    for (let x = 580; x < (i === 8 ? 760 : 930); x += 8) g.lineTo(x, 150 + i * 50 + Math.sin(x * (0.2 + i * 0.013)) * 7);
    g.stroke();
  }
});

/** A toothed wheel, flat on the dial. */
const wheel = (radius, teeth, thick) => {
  const shape = new THREE.Shape();
  for (let i = 0; i < teeth * 4; i++) {
    const a = (i / (teeth * 4)) * TURN;
    const r = i % 4 < 2 ? radius : radius * 0.93;
    shape[i ? "lineTo" : "moveTo"](Math.cos(a) * r, Math.sin(a) * r);
  }
  for (let i = 0; i < 5; i++) {
    const a = (i / 5) * TURN;
    const hole = new THREE.Path();
    hole.absarc(Math.cos(a) * radius * 0.56, Math.sin(a) * radius * 0.56, radius * 0.2, 0, TURN, true);
    shape.holes.push(hole);
  }
  return new THREE.ExtrudeGeometry(shape, { depth: thick, bevelEnabled: true, bevelThickness: 0.001, bevelSize: 0.001, bevelSegments: 1, curveSegments: 18 }).rotateX(-Math.PI / 2);
};

const WORKING = new THREE.Color("#ffb347").multiplyScalar(1.3);
const READY = new THREE.Color("#2fdc62").multiplyScalar(1.6);
const RESTING = new THREE.Color("#2b2416");

export async function buildOrrery(scene, base, small) {
  const kit = createKit(scene, base, small);
  const { add, glow, jobs, surface } = kit;
  const wood = surface("parquet", 2, 2, true);
  wood.color.set("#6f4a30");
  wood.roughnessMap = null;
  wood.roughness = 0.62;
  const dark = surface("parquet", 3, 0.4, true);
  dark.color.set("#4a2a19");
  dark.roughnessMap = null;
  dark.roughness = 0.5;
  const steel = new THREE.MeshStandardMaterial({ color: "#8d9099", roughness: 0.28, metalness: 0.95 });

  const brick = surface("brick", 4.4, 2.2);
  brick.color.set("#59607a");
  add(scene, new THREE.PlaneGeometry(7, 3.5), brick, [0, 1.75, -1.5]);
  const floor = surface("parquet", 3.5, 2.5, true);
  floor.color.set("#2d2b33");
  add(scene, new THREE.PlaneGeometry(7, 6), floor, [0, 0, 1], [-Math.PI / 2, 0, 0]);

  // A round table, the box of the orrery and its dial.
  add(scene, new THREE.CylinderGeometry(0.86, 0.84, 0.045, 96), wood, [0, TABLE - 0.0225, 0]);
  add(scene, new THREE.CylinderGeometry(0.05, 0.08, TABLE, 32), dark, [0, TABLE / 2 - 0.03, 0]);
  const body = new THREE.Group();
  body.position.y = TABLE;
  scene.add(body);
  const side = [[0, 0], [0.5, 0], [0.5, 0.012], [0.482, 0.02], [0.478, 0.04], [0.49, 0.048], [0.486, 0.056], [0, 0.056]].map(([x, y]) => new THREE.Vector2(x, y));
  add(body, new THREE.LatheGeometry(side, 128), dark);
  add(body, new THREE.TorusGeometry(0.466, 0.007, 16, 160), brass, [0, DIAL + 0.003, 0], [Math.PI / 2, 0, 0]);
  add(body, new THREE.CircleGeometry(0.46, 128), new THREE.MeshStandardMaterial({ map: dialFace(), roughness: 0.78, metalness: 0.3 }), [0, DIAL + 0.002, 0], [-Math.PI / 2, 0, 0]);
  for (let i = 0; i < 4; i++) {
    const a = (i / 4 + 0.125) * TURN;
    add(body, new THREE.SphereGeometry(0.02, 24, 16), brass, [Math.sin(a) * 0.47, -0.002, Math.cos(a) * 0.47]);
  }
  const wheels = [[0.1, 40, 0], [0.078, 32, 1], [0.056, 24, 2]].map(([radius, teeth, i]) => add(body, wheel(radius, teeth, 0.007), i === 1 ? steel : brass, [0, DIAL + 0.008 + i * 0.011, 0]));
  const small1 = add(body, wheel(0.044, 18, 0.007), steel, [0.14, DIAL + 0.008, 0.02]);
  add(body, new THREE.CylinderGeometry(0.008, 0.008, 0.03, 20), brass, [0.14, DIAL + 0.014, 0.02]);
  const post = [[0.03, 0], [0.03, 0.012], [0.014, 0.024], [0.012, 0.12], [0.02, 0.135], [0.012, 0.15], [0.009, 0.24], [0.016, 0.252], [0.016, 0.26], [0, 0.262]].map(([x, y]) => new THREE.Vector2(x, y));
  add(body, new THREE.LatheGeometry(post, 40), brass, [0, DIAL + 0.03, 0]);

  // The sun: the main branch.
  const pick = [];
  const heart = new THREE.Vector3(0, DIAL + SUN, 0);
  const gold = new THREE.Color("#ffffff");
  const sun = add(body, new THREE.SphereGeometry(0.066, 48, 32), new THREE.MeshBasicMaterial({ map: sunSkin(), color: gold.clone() }), heart.toArray());
  sun.castShadow = sun.receiveShadow = false;
  sun.userData.pick = { kind: "sun" };
  pick.push(sun);
  add(body, new THREE.TorusGeometry(0.083, 0.0035, 12, 80), brass, heart.toArray(), [Math.PI / 2, 0, 0]);
  add(body, new THREE.TorusGeometry(0.083, 0.0035, 12, 80), brass, heart.toArray());
  const light = glow(body, "#ffbe6e", 0.6, heart.toArray(), 2.6);

  // Three orders, each on its own arm at its own height.
  const orders = PLANETS.map((planet, i) => {
    const arm = new THREE.Group();
    const level = DIAL + 0.075 + (2 - i) * 0.02;
    arm.position.y = level;
    body.add(arm);
    add(arm, new THREE.CylinderGeometry(0.017, 0.017, 0.014, 32), brass);
    const rod = add(arm, new THREE.CylinderGeometry(0.0042, 0.0042, 1, 14), brass, [0, 0, 0], [Math.PI / 2, 0, 0]);
    add(arm, new THREE.SphereGeometry(0.013, 20, 14), brass, [0, 0, -0.055]);
    const tip = new THREE.Group();
    arm.add(tip);
    const rise = SUN + DIAL + planet.low - level;
    const stem = add(tip, new THREE.CylinderGeometry(0.0034, 0.0034, 1, 12), brass);
    add(tip, new THREE.SphereGeometry(0.009, 18, 12), brass);
    const lamp = add(tip, new THREE.SphereGeometry(0.0075, 16, 12), new THREE.MeshBasicMaterial({ color: RESTING.clone() }), [0, rise - planet.size - 0.016, 0]);
    lamp.castShadow = false;
    const globe = new THREE.Group();
    arm.add(globe);
    const ball = add(globe, new THREE.SphereGeometry(planet.size, 40, 28), new THREE.MeshPhysicalMaterial({ map: planetSkin(planet), roughness: 0.32, clearcoat: 0.7, clearcoatRoughness: 0.2 }));
    if (i === 1) add(globe, new THREE.TorusGeometry(planet.size * 1.62, 0.0026, 10, 72), brass, [0, 0, 0], [Math.PI / 2 - 0.36, 0, 0]);
    const moon = i === 2 ? add(globe, new THREE.SphereGeometry(0.0085, 20, 14), steel, [planet.size * 1.8, 0, 0]) : null;
    const touch = new THREE.Mesh(new THREE.SphereGeometry(planet.size * 2, 12, 8), new THREE.MeshBasicMaterial({ visible: false }));
    touch.userData.pick = { kind: "order", index: i };
    globe.add(touch);
    pick.push(touch);
    return { ...planet, arm, rod, tip, stem, lamp, globe, ball, moon, rise, turn: PLACES.idle, goal: PLACES.idle, phase: "idle", sink: 0 };
  });

  // Beside it, what was on the table of the man who found the law.
  const paper = add(scene, new THREE.PlaneGeometry(0.34, 0.24), new THREE.MeshStandardMaterial({ map: notebook(), roughness: 0.95 }), [-0.62, TABLE + 0.012, 0.28], [-Math.PI / 2, 0, 0.42]);
  paper.castShadow = false;
  const cover = kit.box(scene, [0.36, 0.018, 0.26], [-0.62, TABLE + 0.0025, 0.28], new THREE.MeshStandardMaterial({ color: "#3b1f16", roughness: 0.7 }), 0.004);
  cover.rotation.y = 0.42;
  const pen = add(scene, new THREE.CylinderGeometry(0.0045, 0.0045, 0.15, 14), metal, [-0.52, TABLE + 0.02, 0.36], [0, 0.9, Math.PI / 2]);
  pen.castShadow = true;

  const above = new THREE.SpotLight("#dfe4ff", 6, 6, 0.5, 0.9, 1.8);
  above.position.set(-0.9, 2.7, 1.5);
  above.target.position.set(0, TABLE, 0);
  above.castShadow = true;
  above.shadow.mapSize.set(small ? 1024 : 2048, small ? 1024 : 2048);
  above.shadow.bias = -0.0004;
  above.shadow.normalBias = 0.008;
  scene.add(above, above.target);
  glow(scene, "#6f78ff", 3.2, [1.7, 1.7, -0.9], 3.4);
  glow(scene, "#6f78ff", 1.8, [-1.9, 1.5, -0.9], 3);
  scene.add(new THREE.HemisphereLight("#626b9c", "#1a1410", 0.5));

  await Promise.all(jobs);

  let first = true;
  let flare = 0;
  /** `phases[i]`: idle, run, checks, review, wait, merged or discarded. */
  const set = ({ phases }) => {
    phases.forEach((phase, i) => {
      const o = orders[i];
      if (o.phase === phase && !first) return;
      // A new round starts behind the last one, never backwards.
      if (phase === "idle" || (phase === "run" && o.turn > 0.9)) o.turn = o.turn % 1 > 0.5 ? (o.turn % 1) - 1 : o.turn % 1;
      o.phase = phase;
      o.goal = PLACES[phase] - (phase === "wait" || phase === "merged" ? (1 - i) * 0.035 : 0) + (phase === "idle" ? i * 0.035 : 0);
      if (first) {
        o.turn = o.goal;
        o.sink = phase === "merged" ? 1 : 0;
      }
    });
    first = false;
  };

  const soft = (k) => k * k * (3 - 2 * k);
  /** Returns true while something throws a moving shadow. */
  const tick = (time, dt, still) => {
    let moving = false;
    orders.forEach((o, i) => {
      const left = o.goal - o.turn;
      if (Math.abs(left) > 0.0004) {
        const step = still ? Math.abs(left) : dt * Math.min(0.17, 0.02 + Math.abs(left) * 1.2);
        o.turn += Math.sign(left) * Math.min(Math.abs(left), step);
        moving = true;
      }
      const into = o.phase === "merged" ? 1 : 0;
      if (o.sink !== into) {
        const before = o.sink;
        o.sink = still ? into : THREE.MathUtils.clamp(o.sink + Math.sign(into - o.sink) * (dt / 1.5), 0, 1);
        if (before < 0.8 && o.sink >= 0.8 && into) flare = 1;
        moving = true;
      }
      const k = soft(o.sink);
      const reach = o.orbit * (1 - k * 0.75);
      o.arm.rotation.y = o.turn * TURN;
      o.rod.scale.y = reach;
      o.rod.position.z = reach / 2;
      o.tip.position.z = reach;
      const height = o.rise - o.size;
      o.stem.scale.y = height;
      o.stem.position.y = height / 2;
      o.globe.position.set(0, THREE.MathUtils.lerp(o.rise, heart.y - o.arm.position.y, k), o.orbit * (1 - k));
      o.globe.scale.setScalar(Math.max(0.001, 1 - k * k));
      if (!still) o.ball.rotation.y = time * (0.5 - i * 0.1);
      if (o.moon && !still) o.moon.position.set(Math.cos(time * 0.9) * o.size * 1.8, 0, Math.sin(time * 0.9) * o.size * 1.8);
      const busy = o.phase === "run" || o.phase === "checks" || o.phase === "review";
      o.lamp.material.color.lerp(o.phase === "wait" ? READY : busy ? WORKING : RESTING, still ? 1 : 1 - Math.exp(-dt * 8));
    });
    if (!still) {
      const pace = moving ? 0.5 : 0.12;
      wheels.forEach((w, i) => { w.rotation.y += dt * pace * (i % 2 ? -1 : 1) * (1 + i * 0.3); });
      small1.rotation.y -= dt * pace * 2.3;
    }
    flare = Math.max(0, flare - dt / 1.6);
    const heat = 1.3 + flare * 1.3 + (still ? 0 : Math.sin(time * 1.4) * 0.04);
    sun.material.color.copy(gold).multiplyScalar(heat);
    if (!still) sun.rotation.y = time * 0.07;
    sun.scale.setScalar(1 + flare * 0.16);
    light.intensity = 0.5 * heat;
    return moving;
  };
  return { set, tick, pick };
}
