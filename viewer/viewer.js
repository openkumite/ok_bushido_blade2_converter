// Bundled into viewer.bundle.js (see README): pages opened from disk cannot load ES modules.
import * as THREE from 'three';
import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js';
import { GLTFLoader } from 'three/examples/jsm/loaders/GLTFLoader.js';

const waiting = new Map();
window.glbReady = (rel, data) => waiting.get(rel)?.(data);

/** Loads "<file>.glb.js" by script tag: gzipped base64, because fetch() is blocked on file://. */
async function loadGlb(rel) {
  const text = await new Promise((ok, fail) => {
    const s = document.createElement('script');
    waiting.set(rel, d => { waiting.delete(rel); s.remove(); ok(d); });
    s.onerror = () => { waiting.delete(rel); s.remove(); fail(new Error('Cannot load ' + rel + '.js')); };
    s.src = rel + '.js';
    document.head.append(s);
  });
  const zipped = Uint8Array.from(atob(text), c => c.charCodeAt(0));
  const bytes = await new Response(new Blob([zipped]).stream().pipeThrough(new DecompressionStream('gzip'))).arrayBuffer();
  return new GLTFLoader().parseAsync(bytes, '');
}

export class Viewer {
  constructor(box) {
    this.box = box;
    this.gl = new THREE.WebGLRenderer({ antialias: true, alpha: true });
    this.gl.setPixelRatio(Math.min(devicePixelRatio, 2));
    box.prepend(this.gl.domElement);
    this.scene = new THREE.Scene();
    this.camera = new THREE.PerspectiveCamera(40, 1, 0.05, 500);
    this.controls = new OrbitControls(this.camera, this.gl.domElement);
    this.controls.enableDamping = true;
    this.scene.add(new THREE.HemisphereLight(0xffffff, 0x8a7f78, 2.6));
    const sun = new THREE.DirectionalLight(0xffffff, 1.6);
    sun.position.set(2, 5, 4);
    this.scene.add(sun);
    this.grid = new THREE.GridHelper(20, 20, 0x7a3a2a, 0x3a3432);
    this.scene.add(this.grid);
    this.clock = new THREE.Clock();
    this.speed = 1;
    this.follow = true;
    this.token = 0;
    new ResizeObserver(() => this.resize()).observe(box);
    this.gl.setAnimationLoop(() => this.frame());
  }

  resize() {
    const { clientWidth: w, clientHeight: h } = this.box;
    if (!w || !h) return;
    this.gl.setSize(w, h);
    this.camera.aspect = w / h;
    this.camera.updateProjectionMatrix();
  }

  frame() {
    const dt = this.clock.getDelta();
    if (!this.box.clientWidth) return; // tab hidden
    if (this.mixer) this.mixer.update(this.paused ? 0 : dt * this.speed);
    if (this.pelvis && this.follow) this.track();
    this.controls.update();
    this.gl.render(this.scene, this.camera);
    this.onframe?.(this.action);
  }

  track() {
    const p = this.pelvis.getWorldPosition(new THREE.Vector3());
    p.y = this.controls.target.y;
    this.camera.position.add(p.clone().sub(this.controls.target));
    this.controls.target.copy(p);
  }

  /** Shows a model; returns the loaded glTF, or null if another model was picked meanwhile. */
  async show(rel, kind) {
    const mine = ++this.token;
    const gltf = await loadGlb(rel);
    if (mine !== this.token) return null;
    if (this.model) {
      this.scene.remove(this.model);
      this.model.traverse(o => {
        o.geometry?.dispose();
        if (o.material) { o.material.map?.dispose(); o.material.dispose(); }
      });
    }
    this.model = gltf.scene;
    this.model.traverse(o => { if (o.isSkinnedMesh) o.frustumCulled = false; });
    this.scene.add(this.model);
    this.mixer = this.action = this.pelvis = null;
    this.grid.visible = kind === 'fighter';
    if (kind === 'fighter') {
      this.mixer = new THREE.AnimationMixer(this.model);
      this.pelvis = this.model.getObjectByName('pelvis');
    }
    this.home(kind);
    return gltf;
  }

  home(kind = this.kind) {
    this.kind = kind;
    if (!this.model) return;
    if (kind === 'fighter') {
      this.controls.target.set(0, 0.95, 0);
      this.camera.position.set(1.2, 1.5, 4);
      return;
    }
    const b = new THREE.Box3().setFromObject(this.model);
    const c = b.getCenter(new THREE.Vector3()), r = b.getSize(new THREE.Vector3()).length() / 2;
    if (kind === 'arena') c.y = Math.max(b.min.y, 0);
    this.controls.target.copy(c);
    this.camera.position.copy(c).add(new THREE.Vector3(...(kind === 'arena' ? [0.7, 0.7, 1] : [1, 0.4, 0.8])).multiplyScalar(r * (kind === 'arena' ? 1 : 1.9)));
  }

  play(clip) {
    this.mixer.stopAllAction();
    this.action = this.mixer.clipAction(clip).reset().play();
    this.mixer.update(0);
  }

  /** Puts a weapon model in the fighter's hand (null empties it). */
  async arm(rel) {
    const hand = this.model.getObjectByName('weapon_1');
    const model = this.model;
    const w = rel && (await loadGlb(rel)).scene;
    if (model !== this.model) return;
    hand.clear();
    if (w) hand.add(w);
  }
}

export { loadGlb };
