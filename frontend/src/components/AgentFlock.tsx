import { useEffect, useRef } from "react";
import * as THREE from "three";
import { stickerSvg } from "./Sticker";
import { atRest, flockSpots, kick, scrollSpeed, scrollTilt, settle, swayRoll, type Bounce } from "../lib/flock";

/** One sticker of the flock. `dot`: the working dot's colour token (`accent`, or `bad` when Stalled); none when idle. */
export type FlockAgent = { id: string; svg: string; lead: boolean; working: boolean; dot: "accent" | "bad" | null; tip: string };

/** The texture's side in pixels: high enough to stay crisp at 108% on a retina screen. */
const TEX = 512;
const FOV = 30;
const CAMERA_Z = 10;
/** How deep the flock goes: the farthest sticker sits this far behind the nearest. */
const DEPTH = 4;
/** An idle sticker's opacity: still in its own colours, behind the working ones at full strength. */
const IDLE = 0.35;

const token = (name: string) => getComputedStyle(document.documentElement).getPropertyValue(`--color-${name}`).trim();

/** An agent's sticker drawn on a canvas, with its dot in the bottom-right corner, as a texture. */
async function stickerTexture(a: FlockAgent): Promise<THREE.Texture> {
  const img = new Image(TEX, TEX);
  img.src = "data:image/svg+xml;charset=utf-8," + encodeURIComponent(stickerSvg(a.svg, a.lead));
  await img.decode();
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = TEX;
  const g = canvas.getContext("2d")!;
  g.drawImage(img, 0, 0, TEX, TEX);
  if (a.dot) {
    // The sticker's canvas is 128 units with 14 of margin: the dot sits on the art's corner, at (88, 88).
    const at = ((88 + 14) / 128) * TEX;
    g.beginPath();
    g.arc(at, at, TEX * 0.075, 0, Math.PI * 2);
    g.fillStyle = token(a.dot);
    g.fill();
    g.lineWidth = TEX * 0.025;
    g.strokeStyle = token("ink-950");
    g.stroke();
  }
  const t = new THREE.CanvasTexture(canvas);
  t.colorSpace = THREE.SRGBColorSpace;
  t.anisotropy = 4;
  return t;
}

type Sprite = {
  id: string;
  /** The look its texture was drawn for: svg, dot and lead. */
  look: string;
  mesh: THREE.Mesh<THREE.PlaneGeometry, THREE.MeshBasicMaterial>;
  /** Its spot in world units at its depth, and its side. */
  x: number;
  y: number;
  z: number;
  side: number;
  near: number;
  phase: number;
  /** Its own clock: it stops while the cursor is on it, so it holds still. */
  t: number;
  push: THREE.Vector2;
  tilt: THREE.Vector2;
  scale: number;
  /** Its bounce away from its spot as the page scrolls, and its forward tilt for the scroll's speed. */
  bounce: Bounce;
  lean: number;
};

/** What changes an agent's texture: its art, its dot and the lead's ring. */
const lookOf = (a: FlockAgent) => `${a.dot}:${a.lead}:${a.svg}`;

/**
 * The Home's agent flock: each agent's sticker on a plane at its own depth in a three.js scene. Stickers drift; the
 * cursor pushes them gently and they tilt toward it; the one under the cursor holds still, grows to 108% and shows its
 * tooltip; a click opens its chat. Scrolling `scroller` kicks each one along (the near ones more), swaying and tilting
 * it, and a spring settles it back on its spot. Under reduced motion nothing moves. Without WebGL it draws nothing.
 *
 * The renderer and scene are made once per mount. A change of agents redraws only the textures whose look changed and
 * re-places the stickers; a tooltip's text is read when it shows.
 */
export default function AgentFlock({
  agents,
  phone,
  title,
  scroller,
  onOpen,
}: {
  agents: FlockAgent[];
  phone: boolean;
  /** On a phone, where the title sits: its top and bottom as shares of the flock's height. */
  title: [number, number];
  scroller: HTMLElement | null;
  onOpen: (id: string) => void;
}) {
  const box = useRef<HTMLDivElement>(null);
  const tip = useRef<HTMLDivElement>(null);
  const openRef = useRef(onOpen);
  openRef.current = onOpen;
  const agentsRef = useRef(agents);
  agentsRef.current = agents;
  const phoneRef = useRef(phone);
  phoneRef.current = phone;
  const titleRef = useRef(title);
  titleRef.current = title;
  /** The mounted scene's reaction to a scroll step of `delta` pixels (down positive). Null without WebGL. */
  const kickRef = useRef<((delta: number) => void) | null>(null);
  /** The mounted scene's update: matches its stickers to `agentsRef`, `phoneRef` and `titleRef`. Null without WebGL. */
  const sync = useRef<(() => void) | null>(null);
  const key = agents.map((a) => `${a.id}:${a.working}:${a.dot}:${a.lead}:${a.svg.length}`).join("|");

  useEffect(() => {
    const el = box.current;
    if (!el) return;
    let renderer: THREE.WebGLRenderer;
    try {
      renderer = new THREE.WebGLRenderer({ alpha: true, antialias: true });
    } catch {
      return;
    }
    const calm = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
    renderer.setClearColor(0x000000, 0);
    const canvas = renderer.domElement;
    canvas.style.display = "block";
    el.appendChild(canvas);
    const scene = new THREE.Scene();
    const camera = new THREE.PerspectiveCamera(FOV, 1, 0.1, 100);
    camera.position.z = CAMERA_Z;
    const geometry = new THREE.PlaneGeometry(1, 1);
    /** The stickers on screen, in the agents' order. */
    let sprites: Sprite[] = [];
    const byId = new Map<string, Sprite>();
    /** The look each agent's texture is being drawn for: a texture that comes back for an older look is dropped. */
    const drawing = new Map<string, string>();
    let made = 0;
    let width = 0;
    let height = 0;
    let disposed = false;

    /** Half the visible height, in world units, of a plane at depth z. */
    const halfH = (z: number) => Math.tan(((FOV / 2) * Math.PI) / 180) * (CAMERA_Z - z);
    // Each sticker's spot, from the stickers shown in the agents' order and the box's shape.
    const arrange = () => {
      sprites = agentsRef.current.map((a) => byId.get(a.id)).filter((x): x is Sprite => !!x);
      layout();
    };
    const layout = () => {
      const of = new Map(agentsRef.current.map((a) => [a.id, a]));
      const fliers = sprites.map((x) => ({ working: of.get(x.id)?.working ?? false, lead: of.get(x.id)?.lead ?? false }));
      const aspect = width / Math.max(1, height);
      const spots = flockSpots(fliers, phoneRef.current, aspect, titleRef.current);
      sprites.forEach((x, i) => {
        const spot = spots[i];
        x.z = -DEPTH + spot.depth * DEPTH;
        x.near = spot.depth;
        // Far ones first, so the near ones draw over them.
        x.mesh.renderOrder = Math.round(spot.depth * 1000);
        x.mesh.material.opacity = fliers[i].working ? 1 : IDLE;
        const h = halfH(x.z);
        x.x = (spot.x - 0.5) * 2 * h * aspect;
        x.y = (0.5 - spot.y) * 2 * h;
        x.side = spot.size * 2 * h;
      });
    };
    const resize = () => {
      width = el.clientWidth;
      height = el.clientHeight;
      renderer.setSize(width, height, false);
      canvas.style.width = `${width}px`;
      canvas.style.height = `${height}px`;
      camera.aspect = width / Math.max(1, height);
      camera.updateProjectionMatrix();
      layout();
      if (calm) draw(0);
    };

    // The cursor, in normalized device coordinates; null when it's off the flock.
    let pointer: THREE.Vector2 | null = null;
    let hovered: Sprite | null = null;
    const ray = new THREE.Raycaster();
    const pick = () => {
      if (!pointer) return null;
      ray.setFromCamera(pointer, camera);
      const hit = ray.intersectObjects(sprites.map((s) => s.mesh))[0];
      return sprites.find((s) => s.mesh === hit?.object) ?? null;
    };
    const hideTip = () => {
      if (tip.current) tip.current.style.opacity = "0";
    };
    const showTip = (e: PointerEvent) => {
      const t = tip.current;
      if (!t) return;
      if (!hovered) return hideTip();
      const r = el.getBoundingClientRect();
      const id = hovered.id;
      t.textContent = agentsRef.current.find((a) => a.id === id)?.tip ?? "";
      t.style.opacity = "1";
      t.style.transform = `translate(${Math.min(e.clientX - r.left + 14, r.width - t.offsetWidth - 4)}px, ${e.clientY - r.top + 16}px)`;
    };
    const onMove = (e: PointerEvent) => {
      const r = canvas.getBoundingClientRect();
      pointer = new THREE.Vector2(((e.clientX - r.left) / r.width) * 2 - 1, -((e.clientY - r.top) / r.height) * 2 + 1);
      hovered = pick();
      canvas.style.cursor = hovered ? "pointer" : "";
      showTip(e);
    };
    const onLeave = () => {
      pointer = null;
      hovered = null;
      canvas.style.cursor = "";
      hideTip();
    };
    const onClick = () => {
      if (hovered) openRef.current(hovered.id);
    };
    canvas.addEventListener("pointermove", onMove);
    canvas.addEventListener("pointerleave", onLeave);
    canvas.addEventListener("click", onClick);

    // The page's scroll speed, for the stickers' forward tilt.
    let speed = 0;
    const ease = (from: number, to: number, k: number) => from + (to - from) * k;
    let last = performance.now();
    const draw = (now: number) => {
      const dt = Math.min(0.05, (now - last) / 1000);
      last = now;
      speed = scrollSpeed(speed, dt);
      for (const s of sprites) {
        const m = s.mesh;
        // The one under the cursor holds still: its clock and its bounce stop.
        if (!calm && s !== hovered) {
          s.t += dt;
          settle(s.bounce, dt, height);
          s.lean = scrollTilt(speed);
        }
        const driftX = calm ? 0 : Math.sin(s.t * 0.35 + s.phase) * 0.12 * s.side;
        const driftY = calm ? 0 : Math.cos(s.t * 0.28 + s.phase * 1.3) * 0.1 * s.side;
        // The bounce is in the box's pixels: world units per pixel at the sticker's depth.
        const perPx = (2 * halfH(s.z)) / Math.max(1, height);
        const bounceX = calm ? 0 : s.bounce.x * perPx;
        const bounceY = calm ? 0 : s.bounce.y * perPx;
        let pushX = 0;
        let pushY = 0;
        let tiltX = 0;
        let tiltY = 0;
        if (!calm && pointer) {
          const h = halfH(s.z);
          const cx = pointer.x * h * camera.aspect;
          const cy = pointer.y * h;
          const dx = s.x + driftX + bounceX - cx;
          const dy = s.y + driftY + bounceY - cy;
          const d = Math.hypot(dx, dy);
          const reach = s.side * 1.8;
          if (s !== hovered && d < reach && d > 0) {
            const f = ((reach - d) / reach) * 0.35 * s.side;
            pushX = (dx / d) * f;
            pushY = (dy / d) * f;
          }
          // Tilt toward the cursor, small and clamped, so the sticker never distorts.
          const clamp = (v: number) => Math.max(-1, Math.min(1, v));
          tiltY = -clamp(dx / (s.side * 3)) * 0.22;
          tiltX = clamp(dy / (s.side * 3)) * 0.22;
        }
        s.push.set(ease(s.push.x, pushX, 0.08), ease(s.push.y, pushY, 0.08));
        s.tilt.set(ease(s.tilt.x, tiltX, 0.08), ease(s.tilt.y, tiltY, 0.08));
        s.scale = calm ? 1 : ease(s.scale, s === hovered ? 1.08 : 1, 0.15);
        m.position.set(s.x + driftX + bounceX + s.push.x, s.y + driftY + bounceY + s.push.y, s.z);
        // The scroll's tilt and sway add to the cursor's, still small enough that the sticker never distorts.
        const lean = calm ? 0 : s.lean;
        const roll = calm ? 0 : Math.sin(s.t * 0.25 + s.phase) * 0.05 + swayRoll(s.bounce);
        m.rotation.set(Math.max(-0.3, Math.min(0.3, s.tilt.x + lean)), s.tilt.y, roll);
        m.scale.setScalar(s.side * s.scale);
      }
      renderer.render(scene, camera);
    };

    // Draw only while the flock is on screen and the tab is visible.
    let frame = 0;
    let visible = true;
    const loop = (now: number) => {
      frame = 0;
      if (disposed || calm || !visible || document.hidden) return;
      draw(now);
      frame = requestAnimationFrame(loop);
    };
    const wake = () => {
      if (!frame && !calm && visible && !document.hidden) {
        last = performance.now();
        frame = requestAnimationFrame(loop);
      }
    };
    const refresh = () => {
      arrange();
      if (calm) draw(performance.now());
      else wake();
    };
    // A scroll step kicks the stickers (not the one under the cursor) and wakes the loop; off screen it's ignored.
    kickRef.current = (delta) => {
      if (calm || !visible || document.hidden) return;
      speed += delta;
      for (const s of sprites) if (s !== hovered) kick(s.bounce, delta, s.near, s.phase);
      wake();
    };
    const seen = new IntersectionObserver(([e]) => {
      visible = e.isIntersecting;
      wake();
    });
    seen.observe(el);
    document.addEventListener("visibilitychange", wake);
    const sized = new ResizeObserver(resize);
    sized.observe(el);

    const drop = (x: Sprite) => {
      scene.remove(x.mesh);
      x.mesh.material.map?.dispose();
      x.mesh.material.dispose();
      byId.delete(x.id);
      if (hovered === x) onLeave();
    };
    sync.current = () => {
      const now = agentsRef.current;
      const ids = new Set(now.map((a) => a.id));
      for (const x of [...byId.values()]) if (!ids.has(x.id)) drop(x);
      for (const id of [...drawing.keys()]) if (!ids.has(id)) drawing.delete(id);
      // Draw the textures of new agents and of those whose look changed; the rest keep theirs.
      for (const a of now) {
        const look = lookOf(a);
        if (byId.get(a.id)?.look === look) {
          // Back to the look it shows: a texture still being drawn for another one is dropped when it comes.
          drawing.delete(a.id);
          continue;
        }
        if (drawing.get(a.id) === look) continue;
        drawing.set(a.id, look);
        stickerTexture(a)
          .catch(() => null)
          .then((t) => {
            if (disposed || drawing.get(a.id) !== look) {
              t?.dispose();
              return;
            }
            drawing.delete(a.id);
            if (!t) return;
            const x = byId.get(a.id);
            if (x) {
              x.mesh.material.map?.dispose();
              x.mesh.material.map = t;
              x.mesh.material.needsUpdate = true;
              x.look = look;
            } else {
              const material = new THREE.MeshBasicMaterial({ map: t, transparent: true, opacity: a.working ? 1 : IDLE, depthWrite: false });
              const mesh = new THREE.Mesh(geometry, material);
              scene.add(mesh);
              byId.set(a.id, { id: a.id, look, mesh, x: 0, y: 0, z: 0, side: 1, near: 0, phase: made++ * 1.7, t: 0, push: new THREE.Vector2(), tilt: new THREE.Vector2(), scale: 1, bounce: atRest(), lean: 0 });
            }
            refresh();
          });
      }
      // A working, phone or title change only moves the stickers.
      refresh();
    };
    // The first sync comes from the effect below, which runs right after this one.
    resize();

    return () => {
      disposed = true;
      sync.current = null;
      kickRef.current = null;
      cancelAnimationFrame(frame);
      seen.disconnect();
      sized.disconnect();
      document.removeEventListener("visibilitychange", wake);
      for (const x of [...byId.values()]) drop(x);
      geometry.dispose();
      renderer.dispose();
      // dispose() leaves the WebGL context to the garbage collector: free it now.
      renderer.forceContextLoss();
      canvas.remove();
    };
  }, []);

  // `key` stands for the agents' looks and states (not their tooltips): a new array with the same agents changes nothing.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(() => sync.current?.(), [key, phone, title[0], title[1]]);

  useEffect(() => {
    if (!scroller) return;
    let top = scroller.scrollTop;
    const onScroll = () => {
      const delta = scroller.scrollTop - top;
      top = scroller.scrollTop;
      kickRef.current?.(delta);
    };
    scroller.addEventListener("scroll", onScroll, { passive: true });
    return () => scroller.removeEventListener("scroll", onScroll);
  }, [scroller]);

  return (
    <div ref={box} className="absolute inset-0">
      <div
        ref={tip}
        role="tooltip"
        className="pointer-events-none absolute left-0 top-0 z-10 whitespace-nowrap rounded-lg border border-line-strong bg-ink-800/95 px-2 py-1 font-mono text-[11px] text-fg opacity-0 shadow-xl backdrop-blur transition-opacity"
      />
    </div>
  );
}
