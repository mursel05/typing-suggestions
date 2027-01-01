import { gsap } from "gsap";
import * as THREE from "three";
import { RoundedBoxGeometry } from "three/examples/jsm/geometries/RoundedBoxGeometry.js";
import { reducedMotion, whileVisible } from "../lib/dom";

const words = ["thank", "you", "tomorrow", "meeting", "hello", "forward", "please", "morning", "great", "weekend", "team", "email", "review", "happy"];
const SKY = 0x38bdf8;

function textTexture(text: string, width: number, height: number, font: string, color: string) {
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const context = canvas.getContext("2d")!;
  context.font = font;
  context.fillStyle = color;
  context.textAlign = "center";
  context.textBaseline = "middle";
  context.fillText(text, width / 2, height / 2);
  const texture = new THREE.CanvasTexture(canvas);
  texture.colorSpace = THREE.SRGBColorSpace;
  texture.anisotropy = 8;
  return texture;
}

export function createKeycap(canvas: HTMLCanvasElement) {
  const renderer = new THREE.WebGLRenderer({ canvas, antialias: true, alpha: true });
  renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
  const scene = new THREE.Scene();
  const camera = new THREE.PerspectiveCamera(38, 1, 0.1, 100);
  camera.position.set(0, 0, 12);

  const key = new THREE.Group();
  const body = new THREE.Mesh(
    new RoundedBoxGeometry(4.2, 2.6, 1.1, 6, 0.35),
    new THREE.MeshPhysicalMaterial({ color: 0x1e293b, roughness: 0.32, metalness: 0.35, clearcoat: 1, clearcoatRoughness: 0.25 }),
  );
  const label = new THREE.Mesh(
    new THREE.PlaneGeometry(3.4, 1.7),
    new THREE.MeshBasicMaterial({ map: textTexture("Tab ⇥", 1024, 512, "500 230px 'Inter Variable', sans-serif", "#f8fafc"), transparent: true }),
  );
  label.position.z = 0.56;
  const glow = new THREE.Mesh(
    new RoundedBoxGeometry(4.5, 2.9, 0.25, 4, 0.12),
    new THREE.MeshBasicMaterial({ color: SKY, transparent: true, opacity: 0.18 }),
  );
  glow.position.z = -0.7;
  key.add(glow, body, label);
  scene.add(key);

  const ring = new THREE.Mesh(
    new THREE.RingGeometry(2.6, 2.68, 96),
    new THREE.MeshBasicMaterial({ color: SKY, transparent: true, opacity: 0, side: THREE.DoubleSide }),
  );
  scene.add(ring);

  const floating = words.flatMap((word, index) =>
    [0, 1].map((copy) => {
      const sprite = new THREE.Sprite(
        new THREE.SpriteMaterial({
          map: textTexture(word, 512, 128, "400 72px 'Inter Variable', sans-serif", "#94a3b8"),
          transparent: true,
          opacity: 0.16 + ((index + copy) % 4) * 0.07,
          depthWrite: false,
        }),
      );
      const angle = (index / words.length) * Math.PI * 2 + copy * 1.7;
      const radius = 5 + ((index * 7 + copy * 3) % 9);
      sprite.position.set(Math.cos(angle) * radius * 1.4, Math.sin(angle) * radius * 0.7, -3 - ((index * 5 + copy * 11) % 14));
      sprite.scale.set(3, 0.75, 1);
      scene.add(sprite);
      return sprite;
    }),
  );

  const keyLight = new THREE.DirectionalLight(0xffffff, 2.4);
  keyLight.position.set(3, 4, 6);
  const rim = new THREE.PointLight(SKY, 60, 20);
  rim.position.set(-4, -2, 3);
  scene.add(new THREE.AmbientLight(0x8899bb, 0.9), keyLight, rim);

  const pointer = { x: 0, y: 0 };
  window.addEventListener("pointermove", (event) => {
    pointer.x = event.clientX / window.innerWidth - 0.5;
    pointer.y = event.clientY / window.innerHeight - 0.5;
  });

  let home = { x: 0, y: 0, scale: 1 };
  const resize = () => {
    const { clientWidth, clientHeight } = canvas;
    renderer.setSize(clientWidth, clientHeight, false);
    camera.aspect = clientWidth / clientHeight;
    camera.updateProjectionMatrix();
    home = camera.aspect > 1.1 ? { x: 4.1, y: 0.4, scale: Math.min(1, camera.aspect / 1.8) } : { x: 0, y: -2.3, scale: 0.46 };
    key.position.set(home.x, home.y, 0);
    ring.position.set(home.x, home.y, -0.6);
    key.scale.setScalar(home.scale);
    renderer.render(scene, camera);
  };
  new ResizeObserver(resize).observe(canvas);
  resize();

  const press = { depth: 0 };

  if (!reducedMotion) {
    gsap.from(key.rotation, { y: Math.PI * 2, x: 1.2, duration: 2.2, ease: "expo.out" });
    whileVisible(canvas, () => {
      renderer.setAnimationLoop((time) => {
        const seconds = time / 1000;
        const scrolled = window.scrollY / window.innerHeight;
        key.position.y = home.y + Math.sin(seconds * 1.1) * 0.18 + scrolled * 2;
        key.position.z = -press.depth;
        body.rotation.y = label.rotation.y = 0;
        key.rotation.y += (-0.38 + pointer.x * 0.9 + scrolled * 3 - key.rotation.y) * 0.05;
        key.rotation.x += (0.18 + pointer.y * 0.6 - key.rotation.x) * 0.05;
        key.rotation.z = Math.sin(seconds * 0.6) * 0.06;
        floating.forEach((sprite, index) => {
          sprite.position.y += 0.004 + (index % 3) * 0.002;
          if (sprite.position.y > 11) sprite.position.y = -11;
        });
        camera.position.x += (pointer.x * 1.2 - camera.position.x) * 0.04;
        renderer.render(scene, camera);
      });
      return () => renderer.setAnimationLoop(null);
    });
  } else {
    key.rotation.set(0.18, -0.38, 0);
    renderer.render(scene, camera);
  }

  return {
    press() {
      gsap
        .timeline()
        .to(press, { depth: 1.1, duration: 0.09, ease: "power2.in" })
        .to(press, { depth: 0, duration: 0.7, ease: "elastic.out(1, 0.35)" });
      gsap.fromTo(ring.scale, { x: 0.8, y: 0.8 }, { x: 2.6, y: 2.6, duration: 0.9, ease: "expo.out" });
      gsap.fromTo(ring.material, { opacity: 0.9 }, { opacity: 0, duration: 0.9, ease: "power2.out" });
      gsap.fromTo(glow.material, { opacity: 1 }, { opacity: 0.18, duration: 0.8 });
    },
  };
}
