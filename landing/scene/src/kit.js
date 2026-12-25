import * as THREE from "three";
import { RoundedBoxGeometry } from "three/addons/geometries/RoundedBoxGeometry.js";

export const FONT = "'Space Grotesk', system-ui, sans-serif";
export const metal = new THREE.MeshStandardMaterial({ color: "#1c1b1a", roughness: 0.42, metalness: 0.8 });
export const brass = new THREE.MeshStandardMaterial({ color: "#b98a45", roughness: 0.3, metalness: 0.95 });

/** A file lost on a bad connection is asked again: one missing picture must not close the room. */
export async function patiently(load, tries = 4) {
  for (let i = 1; ; i++) {
    try {
      return await load();
    } catch (error) {
      if (i === tries) throw error;
      await new Promise((done) => setTimeout(done, 500 * i));
    }
  }
}

export function canvasTexture(width, height, draw) {
  const canvas = Object.assign(document.createElement("canvas"), { width, height });
  draw(canvas.getContext("2d"), width, height);
  const texture = new THREE.CanvasTexture(canvas);
  texture.colorSpace = THREE.SRGBColorSpace;
  texture.anisotropy = 8;
  return texture;
}

export function createKit(scene, base, small) {
  const images = new THREE.ImageLoader();
  const jobs = [];

  const surface = (name, x, y, low = small) => {
    const map = (kind, srgb) => {
      const t = new THREE.Texture();
      jobs.push(patiently(() => images.loadAsync(`${base}/surfaces/${name}_${kind}${low || kind !== "diff" ? "-m" : ""}.webp`)).then((file) => {
        t.image = file;
        t.needsUpdate = true;
      }));
      t.wrapS = t.wrapT = THREE.RepeatWrapping;
      t.repeat.set(x, y);
      t.anisotropy = 8;
      if (srgb) t.colorSpace = THREE.SRGBColorSpace;
      return t;
    };
    const arm = map("arm");
    return new THREE.MeshStandardMaterial({ map: map("diff", true), normalMap: map("nor"), roughnessMap: arm });
  };

  const add = (parent, geometry, material, position = [0, 0, 0], turn = [0, 0, 0]) => {
    const mesh = new THREE.Mesh(geometry, material);
    mesh.position.set(...position);
    mesh.rotation.set(...turn);
    mesh.castShadow = mesh.receiveShadow = true;
    parent.add(mesh);
    return mesh;
  };

  const box = (parent, size, position, material, radius = 0) =>
    add(parent, radius ? new RoundedBoxGeometry(...size, 3, radius) : new THREE.BoxGeometry(...size), material, position);

  const glow = (parent, color, power, position, reach = 3) => {
    const light = new THREE.PointLight(color, power, reach, 2);
    light.position.set(...position);
    parent.add(light);
    return light;
  };

  return { jobs, surface, add, box, glow };
}
