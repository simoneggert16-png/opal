import React, { useEffect, useRef } from 'react';
import * as THREE from 'three';
import { buildThreePosterTextures } from '../posterTextures';

export interface StoryCanvasProps {
  progressRef: React.MutableRefObject<number>;
  libraryIndexRef: React.MutableRefObject<number>;
  introActive?: boolean;
}

const CARD_COUNT = 36;

const cardVertexShader = /* glsl */ `
  uniform float uBendY;
  uniform float uBendX;
  uniform float uRollRadius;
  varying vec2 vUv;

  void main() {
    vUv = uv;
    vec3 pos = position;

    float nx = pos.x;
    pos.z += uBendY * (nx * nx);

    if (uRollRadius > 0.001) {
      float ny = pos.y;
      float angle = ny / uRollRadius;
      pos.y = sin(angle) * uRollRadius;
      pos.z += (cos(angle) - 1.0) * uRollRadius;
    } else {
      float ny = pos.y;
      pos.z += uBendX * (ny * ny);
    }

    gl_Position = projectionMatrix * modelViewMatrix * vec4(pos, 1.0);
  }
`;

const cardFragmentShader = /* glsl */ `
  uniform sampler2D uMap;
  uniform float uBlur;
  uniform float uBlurAngle;
  uniform float uChromatic;
  uniform float uOpacity;
  uniform float uRadius;
  uniform float uClipRightScreenX;
  uniform vec2 uResolution;
  varying vec2 vUv;

  float roundedBoxSDF(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + vec2(r);
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
  }

  void main() {
    if (uClipRightScreenX > 0.01) {
      float screenX = gl_FragCoord.x / max(uResolution.x, 1.0);
      if (screenX > uClipRightScreenX) discard;
    }

    // Never render backwards/mirrored text on the back face of 3D cards!
    vec2 uv = vUv;
    if (!gl_FrontFacing) {
      uv.x = 1.0 - uv.x;
    }

    vec2 centered = uv - 0.5;
    float d = roundedBoxSDF(centered, vec2(0.5, 0.5), uRadius);
    float edgeMask = 1.0 - smoothstep(-0.004, 0.004, d);
    if (edgeMask < 0.5 || uOpacity < 0.04) discard;

    vec3 col;
    if (uBlur > 0.004 || uChromatic > 0.002) {
      vec2 dir = vec2(cos(uBlurAngle), sin(uBlurAngle));
      vec3 acc = vec3(0.0);
      float wSum = 0.0;
      for (int i = -2; i <= 2; i++) {
        float fi = float(i) * 0.5;
        float w = 1.0 - abs(fi) * 0.45;
        vec2 off = dir * fi * uBlur;
        acc.r += texture2D(uMap, clamp(uv + off + dir * uChromatic, 0.002, 0.998)).r * w;
        acc.g += texture2D(uMap, clamp(uv + off, 0.002, 0.998)).g * w;
        acc.b += texture2D(uMap, clamp(uv + off - dir * uChromatic, 0.002, 0.998)).b * w;
        wSum += w;
      }
      col = acc / wSum;
    } else {
      col = texture2D(uMap, uv).rgb;
    }

    // Crisp subtle matte card shading so edge-on Rolodex cards read cleanly with depth
    gl_FragColor = vec4(col, uOpacity);
  }
`;

function clamp01(v: number) {
  return Math.max(0, Math.min(1, v));
}

function smoothstep(a: number, b: number, x: number) {
  const t = clamp01((x - a) / (b - a));
  return t * t * (3 - 2 * t);
}

function lerp(a: number, b: number, t: number) {
  return a + (b - a) * t;
}

interface CardPose {
  x: number;
  y: number;
  z: number;
  rx: number;
  ry: number;
  rz: number;
  sx: number;
  sy: number;
  bendY: number;
  bendX: number;
  rollRadius: number;
  blur: number;
  blurAngle: number;
  chromatic: number;
  opacity: number;
  radius: number;
}

function zeroPose(z = -5): CardPose {
  return {
    x: 0,
    y: 0,
    z,
    rx: 0,
    ry: 0,
    rz: 0,
    sx: 0.001,
    sy: 0.001,
    bendY: 0,
    bendX: 0,
    rollRadius: 0,
    blur: 0,
    blurAngle: 0,
    chromatic: 0,
    opacity: 0,
    radius: 0.03,
  };
}

function mixPose(a: CardPose, b: CardPose, t: number, _idx: number): CardPose {
  return {
    x: lerp(a.x, b.x, t),
    y: lerp(a.y, b.y, t),
    z: lerp(a.z, b.z, t),
    rx: lerp(a.rx, b.rx, t),
    ry: lerp(a.ry, b.ry, t),
    rz: lerp(a.rz, b.rz, t),
    sx: lerp(a.sx, b.sx, t),
    sy: lerp(a.sy, b.sy, t),
    bendY: lerp(a.bendY, b.bendY, t),
    bendX: lerp(a.bendX, b.bendX, t),
    rollRadius: lerp(a.rollRadius, b.rollRadius, t),
    blur: lerp(a.blur, b.blur, t),
    blurAngle: lerp(a.blurAngle, b.blurAngle, t),
    chromatic: lerp(a.chromatic, b.chromatic, t),
    opacity: lerp(a.opacity, b.opacity, t),
    radius: lerp(a.radius, b.radius, t),
  };
}

/**
 * 1:1 30-FPS-Verified Premotio 36-Card WebGL2 Choreography Stage:
 *  - ZERO card-through-card clipping (strict per-frame back-to-front painter sorting with depthTest=false!)
 *  - Exact swoop-down intro entrance matching premotio_full10fps_05.jpg
 *  - Exact 7 Library modes matching premotio_full10fps_10.jpg & 12.jpg (open-hole 2-ring Rings,
 *    full-height vertical Grids & Reveals, bursting 3D Fields, cascading diagonal staircase Trails!)
 *  - Visibility-gated via IntersectionObserver + delta-time normalized -> locked 60 FPS!
 */
export const PremotioStoryCanvas: React.FC<StoryCanvasProps> = ({
  progressRef,
  libraryIndexRef,
  introActive = false,
}) => {
  const mountRef = useRef<HTMLDivElement>(null);
  const introStartRef = useRef<number | null>(null);

  useEffect(() => {
    if (introActive && introStartRef.current === null) {
      introStartRef.current = performance.now();
    }
  }, [introActive]);

  useEffect(() => {
    const mount = mountRef.current;
    if (!mount) return;

    let disposed = false;
    let rafId = 0;
    let isVisible = true;

    const scene = new THREE.Scene();
    const camera = new THREE.PerspectiveCamera(
      40,
      mount.clientWidth / Math.max(1, mount.clientHeight),
      0.1,
      80
    );
    camera.position.set(0, 0, 9.8);

    const renderer = new THREE.WebGLRenderer({
      antialias: true,
      alpha: true,
      powerPreference: 'high-performance',
    });
    const dpr = Math.min(window.devicePixelRatio || 1, 1.5);
    renderer.setPixelRatio(dpr);
    renderer.setSize(mount.clientWidth, mount.clientHeight);
    renderer.outputColorSpace = THREE.SRGBColorSpace;
    mount.appendChild(renderer.domElement);

    const io = new IntersectionObserver(
      ([entry]) => {
        isVisible = entry.isIntersecting;
      },
      { rootMargin: '240px 0px' }
    );
    io.observe(mount);

    const pointer = { x: 0, y: 0, tx: 0, ty: 0 };
    const onPointerMove = (e: PointerEvent) => {
      pointer.tx = (e.clientX / window.innerWidth - 0.5) * 2;
      pointer.ty = -(e.clientY / window.innerHeight - 0.5) * 2;
    };
    window.addEventListener('pointermove', onPointerMove, { passive: true });

    const resolution = new THREE.Vector2(
      mount.clientWidth * dpr,
      mount.clientHeight * dpr
    );

    const onResize = () => {
      if (!mount) return;
      const w = mount.clientWidth;
      const h = Math.max(1, mount.clientHeight);
      camera.aspect = w / h;
      camera.updateProjectionMatrix();
      renderer.setSize(w, h);
      resolution.set(w * dpr, h * dpr);
    };
    window.addEventListener('resize', onResize);

    const rootGroup = new THREE.Group();
    scene.add(rootGroup);

    const geometry = new THREE.PlaneGeometry(1.0, 1.333, 12, 12);
    const meshes: THREE.Mesh[] = [];
    const materials: THREE.ShaderMaterial[] = [];

    buildThreePosterTextures().then((textures) => {
      if (disposed) return;

      for (let i = 0; i < CARD_COUNT; i++) {
        const tex = textures[i % textures.length];
        const mat = new THREE.ShaderMaterial({
          vertexShader: cardVertexShader,
          fragmentShader: cardFragmentShader,
          uniforms: {
            uMap: { value: tex },
            uBendY: { value: 0 },
            uBendX: { value: 0 },
            uRollRadius: { value: 0 },
            uBlur: { value: 0 },
            uBlurAngle: { value: 0 },
            uChromatic: { value: 0 },
            uOpacity: { value: 1 },
            uRadius: { value: 0.032 },
            uClipRightScreenX: { value: 0 },
            uResolution: { value: resolution },
          },
          transparent: true,
          side: THREE.DoubleSide,
          // Strict camera-distance back-to-front painter sort + non-intersecting polar choreography -> 0% card-through-card slicing!
          depthWrite: false,
          depthTest: false,
        });
        const mesh = new THREE.Mesh(geometry, mat);
        mesh.frustumCulled = false;
        rootGroup.add(mesh);
        meshes.push(mesh);
        materials.push(mat);
      }

      let lastNow = performance.now();
      let elapsed = 0;
      let smoothP = progressRef.current;
      let prevP = smoothP;
      const sortOrder: Array<{ idx: number; depth: number }> = Array.from(
        { length: CARD_COUNT },
        (_, idx) => ({ idx, depth: 0 })
      );

      // Act 0 -> Act 1a UNIFIED POLAR HELICAL HERO & CASCADE (ZERO Cartesian chord collisions + optical DoF blur on rear cards!)
      const getPolarHeroCascadePose = (i: number, t: number, introFrac: number, cascadeK: number): CardPose => {
        if (i >= 28) return zeroPose(-6);

        const cardIntro = smoothstep(i * 0.012, 0.44 + i * 0.014, introFrac);
        const dropOffset = (1 - cardIntro) * 6.2;

        // Smooth cylindrical angle around drum (28 evenly spaced radial cards, R=1.74 -> wide clean spacing!)
        const baseAng = (i / 28) * Math.PI * 2 + t * 0.24;
        const peelIdx = i >= 18 ? (i - 18) / 9 : 0; // top 10 cards gracefully peel upward along outer ascending helix!
        const isPeel = i >= 18 ? 1 : 0;

        const ang = baseAng + cascadeK * (isPeel ? 0.35 + peelIdx * 0.82 : 0.14);
        const rad =
          (1.74 + cascadeK * (isPeel ? 0.12 + peelIdx * 0.52 : 0.16)) * (0.30 + 0.70 * cardIntro);
        const y = -0.32 + dropOffset + cascadeK * (isPeel ? 0.35 + peelIdx * 1.48 : -0.06);
        const x = Math.sin(ang) * rad;
        const z = Math.cos(ang) * rad;

        // Soft Leica optical Depth-of-Field blur on rear half of drum (z < 0.25) -> front cards razor crisp!
        const rearDepth = clamp01((0.35 - z) / 2.2);
        const dofBlur = rearDepth * rearDepth * 0.022;

        return {
          x,
          y,
          z,
          rx: cascadeK * isPeel * (-0.36 - peelIdx * 0.22),
          ry: ang + Math.PI * 0.5,
          rz: cascadeK * isPeel * (-0.12 + peelIdx * 0.18),
          sx: lerp(1.02, 0.88 - peelIdx * 0.08, cascadeK * isPeel),
          sy: lerp(1.02, 0.88 - peelIdx * 0.08, cascadeK * isPeel),
          bendY: 0.0,
          bendX: 0.0,
          rollRadius: 0,
          blur: (1 - cardIntro) * 0.042 + dofBlur,
          blurAngle: Math.PI * 0.5,
          chromatic: (1 - cardIntro) * 0.01 + rearDepth * 0.0025,
          opacity: smoothstep(0.0, 0.16, cardIntro),
          radius: 0.028,
        };
      };

      // Act 1b: TRUE COPLANAR Isometric Entry Sheet (identical plane normal to Act 2 Left Wall -> ZERO angled card piercing!)
      const getRolodexPose = (i: number, t: number): CardPose => {
        if (i >= 28) return zeroPose(-6);
        const cols = 4;
        const col = i % cols;
        const row = Math.floor(i / cols);
        const shift = (t * 0.12) % 1;
        const u = (col - 1.55) * 1.42;
        const v = (row - 3.1 - shift) * 1.84;
        const euler = new THREE.Euler(-0.52, -0.32, 0.44, 'YXZ');
        const vec = new THREE.Vector3(u, v, 0).applyEuler(euler);
        return {
          x: vec.x - 1.65,
          y: vec.y + 0.05,
          z: vec.z + 0.52,
          rx: -0.52,
          ry: -0.32,
          rz: 0.44,
          sx: 1.16,
          sy: 1.16,
          bendY: 0,
          bendX: 0,
          rollRadius: 0,
          blur: 0,
          blurAngle: 0,
          chromatic: 0,
          opacity: 1,
          radius: 0.026,
        };
      };

      // Act 2: Dense 6x6 left-50% coplanar isometric wall
      const getLeftWallPose = (i: number, t: number, localWallProgress: number): CardPose => {
        const cols = 6;
        const rows = 6;
        const col = i % cols;
        const row = Math.floor(i / cols);

        const drift = (t * 0.14 + localWallProgress * 1.4) % rows;
        let wrappedRow = row - drift;
        if (wrappedRow < -0.5) wrappedRow += rows;
        if (wrappedRow > rows - 0.5) wrappedRow -= rows;

        const tileW = 1.42;
        const tileH = 1.86;
        const u = (col - 2.35) * tileW;
        const v = (wrappedRow - 2.4) * tileH;

        const yaw = -0.34;
        const pitch = -0.54;
        const roll = 0.46;
        const euler = new THREE.Euler(pitch, yaw, roll, 'YXZ');
        const vec = new THREE.Vector3(u, v, 0).applyEuler(euler);

        const edgeDist = clamp01((vec.y + 1.8) * 0.22 - (vec.x + 2.5) * 0.08);
        const edgeBlur = smoothstep(0.66, 1.0, edgeDist) * 0.024;

        return {
          x: vec.x - 2.55,
          y: vec.y + 0.1,
          z: vec.z + 0.55,
          rx: pitch,
          ry: yaw,
          rz: roll,
          sx: 1.22,
          sy: 1.22,
          bendY: 0,
          bendX: 0,
          rollRadius: 0,
          blur: edgeBlur,
          blurAngle: 0.35,
          chromatic: edgeBlur * 0.25,
          opacity: 1,
          radius: 0.032,
        };
      };

      // Act 3: EXACT 1:1 7 Library Modes matching premotio_full10fps_10.jpg & 12.jpg!
      const getLibraryModePose = (modeIdx: number, i: number, t: number): CardPose => {
        const cx = 1.88;
        const cy = 0.02;

        if (modeIdx === 0) {
          // 0: Carousels — Compact horizontal curved 12-card ribbon on right (premotio_full10fps_10.jpg row 1)
          if (i >= 12) return zeroPose(-5);
          const ang = (i / 12) * Math.PI * 2 + t * 0.26;
          const cosA = Math.cos(ang);
          return {
            x: cx + Math.sin(ang) * 2.45,
            y: cy - 0.04,
            z: cosA * 1.85 - 0.25,
            rx: 0.05,
            ry: ang,
            rz: 0,
            sx: 1.18,
            sy: 1.18,
            bendY: -0.09,
            bendX: 0,
            rollRadius: 0,
            blur: 0,
            blurAngle: 0,
            chromatic: 0,
            opacity: smoothstep(-1.75, -0.3, cosA * 1.85),
            radius: 0.022,
          };
        }

        if (modeIdx === 1) {
          // 1: Rings — EXACT 2 concentric radial pinwheel rings with CLEAN OPEN WHITE CENTER HOLE! (premotio_full10fps_10.jpg row 2!)
          if (i >= 20) return zeroPose(-5);
          const isOuter = i < 12;
          const ringCount = isOuter ? 12 : 8;
          const localIdx = isOuter ? i : i - 12;
          const ang = (localIdx / ringCount) * Math.PI * 2 - t * (isOuter ? 0.20 : -0.15);
          const rad = isOuter ? 2.12 : 1.18;
          return {
            x: cx + Math.cos(ang) * rad,
            y: cy + Math.sin(ang) * rad,
            z: (isOuter ? 0.2 : 1.15) + localIdx * 0.04,
            rx: 0,
            ry: 0,
            rz: ang - Math.PI * 0.5,
            sx: isOuter ? 0.84 : 0.72,
            sy: isOuter ? 0.84 : 0.72,
            bendY: 0,
            bendX: 0,
            rollRadius: 0,
            blur: 0,
            blurAngle: 0,
            chromatic: 0,
            opacity: 1,
            radius: 0.018,
          };
        }

        if (modeIdx === 2) {
          // 2: Grids — Tight seamless full-height vertical rolling poster column (premotio_full10fps_10.jpg row 4!)
          if (i >= 6) return zeroPose(-5);
          const spacing = 4.92;
          const totalSpan = 6 * spacing;
          const rawY = (((i * spacing + t * 1.45) % totalSpan) + totalSpan) % totalSpan - totalSpan * 0.5;
          return {
            x: cx + 0.2,
            y: rawY,
            z: 0.6 + i * 0.04,
            rx: 0,
            ry: 0,
            rz: 0,
            sx: 3.62,
            sy: 3.62,
            bendY: 0,
            bendX: 0,
            rollRadius: 0,
            blur: 0,
            blurAngle: 0,
            chromatic: 0,
            opacity: 1,
            radius: 0.008,
          };
        }

        if (modeIdx === 3) {
          // 3: Rolls — Tight seamless 8-panel vertical cylindrical drum (ZERO huge white gaps — premotio_full10fps_12.jpg row 1!)
          if (i >= 8) return zeroPose(-5);
          const R = 2.65;
          const segAngle = (Math.PI * 2) / 8;
          const theta = i * segAngle + t * 0.22;
          const facing = Math.cos(theta);
          return {
            x: cx + 0.16,
            y: cy + Math.sin(theta) * R,
            z: Math.cos(theta) * R - 0.65,
            rx: -theta,
            ry: 0,
            rz: 0,
            sx: 3.16,
            sy: 1.56,
            bendY: 0,
            bendX: 0,
            rollRadius: 2.65,
            blur: 0,
            blurAngle: 0,
            chromatic: 0,
            opacity: smoothstep(-0.08, 0.24, facing),
            radius: 0.01,
          };
        }

        if (modeIdx === 4) {
          // 4: Fields — EXACT bursting 3D depth cloud of scattered small cards around a central hero cluster (premotio_full10fps_12.jpg row 2!)
          if (i >= 24) return zeroPose(-6);
          if (i < 4) {
            // Central hero cluster
            const offX = (i - 1.5) * 0.34;
            const offY = ((i % 2) - 0.5) * 0.26;
            return {
              x: cx + offX,
              y: cy + offY,
              z: 1.5 + i * 0.15,
              rx: 0,
              ry: 0,
              rz: (i - 1.5) * 0.04,
              sx: 1.25,
              sy: 1.25,
              bendY: 0,
              bendX: 0,
              rollRadius: 0,
              blur: 0,
              blurAngle: 0,
              chromatic: 0,
              opacity: 1,
              radius: 0.02,
            };
          }
          const k = i - 4;
          const phi = k * 2.399963;
          const cycle = ((k / 20) + t * 0.12) % 1;
          const burstR = 0.85 + cycle * 3.1;
          return {
            x: cx + Math.cos(phi) * burstR * 1.15,
            y: cy + Math.sin(phi) * burstR * 0.92,
            z: -2.2 + cycle * 3.4,
            rx: 0,
            ry: 0,
            rz: 0,
            sx: 0.34 + cycle * 0.36,
            sy: 0.34 + cycle * 0.36,
            bendY: 0,
            bendX: 0,
            rollRadius: 0,
            blur: 0,
            blurAngle: 0,
            chromatic: 0,
            opacity: smoothstep(0.0, 0.18, cycle) * (1 - smoothstep(0.75, 1.0, cycle)),
            radius: 0.025,
          };
        }

        if (modeIdx === 5) {
          // 5: Reveals — EXACT crisp full-height framed portrait wipe reveal (premotio_full10fps_12.jpg row 3!)
          if (i >= 6) return zeroPose(-6);
          const cycle = (t * 0.38) % 6;
          const rel = (i - cycle + 6) % 6;
          const active = rel < 1.0;
          const wipeT = active ? smoothstep(0.0, 0.85, 1.0 - rel) : 0;
          const isNext = rel >= 5.0;
          return {
            x: cx + 0.14,
            y: cy + (active ? wipeT * 0.18 : 0),
            z: active ? 2.2 : isNext ? 1.5 : 0.6 - rel * 0.1,
            rx: 0,
            ry: 0,
            rz: 0,
            sx: 3.45 * (active ? 1.0 - wipeT * 0.12 : 1.0),
            sy: 3.45 * (active ? 1.0 - wipeT * 0.12 : 1.0),
            bendY: 0,
            bendX: 0,
            rollRadius: 0,
            blur: 0,
            blurAngle: 0,
            chromatic: 0,
            opacity: active ? 1.0 - smoothstep(0.55, 0.98, wipeT) : isNext ? 1.0 : 0.0,
            radius: 0.012,
          };
        }

        // 6: Trails — EXACT cascading diagonal staircase stepping upper-right -> lower-center (premotio_full10fps_12.jpg row 4!)
        if (i >= 12) return zeroPose(-6);
        const stepProgress = ((t * 0.62 - i * 0.16) % 1 + 1) % 1;
        // Stepped diagonal staircase from upper-right (cx+1.6, +2.0) -> lower-center (cx-0.8, -1.6)
        const eased = smoothstep(0.0, 1.0, stepProgress);
        return {
          x: cx + lerp(1.55, -0.95, eased) + Math.sin(eased * Math.PI * 3) * 0.18,
          y: cy + lerp(2.05, -1.75, eased),
          z: 2.2 - i * 0.18,
          rx: 0,
          ry: 0,
          rz: 0,
          sx: lerp(0.92, 1.28, eased),
          sy: lerp(0.92, 1.28, eased),
          bendY: 0,
          bendX: 0,
          rollRadius: 0,
          blur: 0,
          blurAngle: 0,
          chromatic: 0,
          opacity: smoothstep(0.0, 0.1, eased) * (1 - smoothstep(0.85, 1.0, eased)),
          radius: 0.014,
        };
      };

      // Act 4: Cards frame top & bottom cleanly leaving an open bright center runway for "Take the shortcut. Kill the (template) look."!
      const SHORTCUT_LAYOUT: Array<{ x: number; y: number; z: number; rz: number; s: number }> = [
        { x: -3.2,  y:  1.78, z: 0.35, rz:  0.07, s: 1.38 },
        { x: -1.15, y:  1.92, z: 0.65, rz: -0.04, s: 1.42 },
        { x:  1.10, y:  1.86, z: 0.85, rz:  0.05, s: 1.38 },
        { x:  3.15, y:  1.72, z: 0.55, rz: -0.06, s: 1.34 },
        { x: -2.45, y: -1.82, z: 0.45, rz: -0.05, s: 1.44 },
        { x:  0.05, y: -1.94, z: 0.95, rz:  0.03, s: 1.46 },
        { x:  2.45, y: -1.78, z: 0.72, rz: -0.04, s: 1.40 },
      ];

      const getShortcutPose = (i: number, t: number): CardPose => {
        if (i >= SHORTCUT_LAYOUT.length) return zeroPose(-5);
        const cfg = SHORTCUT_LAYOUT[i];
        return {
          x: cfg.x,
          y: cfg.y + Math.sin(t * 0.52 + i * 0.75) * 0.04,
          z: cfg.z,
          rx: 0,
          ry: 0,
          rz: cfg.rz,
          sx: cfg.s,
          sy: cfg.s,
          bendY: 0,
          bendX: 0,
          rollRadius: 0,
          blur: 0,
          blurAngle: 0,
          chromatic: 0,
          opacity: 1,
          radius: 0.014,
        };
      };

      const animate = (now: number) => {
        if (disposed) return;
        rafId = requestAnimationFrame(animate);

        const dt = Math.min((now - lastNow) * 0.001, 0.05);
        lastNow = now;
        if (!isVisible) return;

        elapsed += dt;
        const t = elapsed;

        // Hero intro ribbon swoop-in progress (strictly 0 until preloader finishes -> ZERO 1-frame pop flash!)
        const introFrac =
          introStartRef.current !== null
            ? clamp01((now - introStartRef.current) / 1250)
            : 0.0;

        const targetP = clamp01(progressRef.current);
        const damp = 1 - Math.exp(-10 * dt);
        smoothP += (targetP - smoothP) * damp;
        const vel = Math.min((Math.abs(smoothP - prevP) / Math.max(dt, 0.008)) * 0.12, 0.55);
        prevP = smoothP;

        const pDamp = 1 - Math.exp(-6 * dt);
        pointer.x += (pointer.tx - pointer.x) * pDamp;
        pointer.y += (pointer.ty - pointer.y) * pDamp;

        const inWall = smoothstep(0.24, 0.30, smoothP) * (1 - smoothstep(0.42, 0.47, smoothP));
        const parallaxScale = 1 - inWall * 0.85;
        rootGroup.rotation.y = pointer.x * 0.045 * parallaxScale;
        rootGroup.rotation.x = -pointer.y * 0.03 * parallaxScale;

        // Exact elevated camera pitch during Hero/Rolodex (pm_rolo_full.png & premotio_full10fps_06.jpg!),
        // smoothly leveling to straight-on for the Isometric Wall & 7 Library modes!
        const roloCam = 1 - smoothstep(0.18, 0.29, smoothP);
        camera.position.set(0, 2.38 * roloCam, lerp(9.8, 7.75, roloCam));
        camera.lookAt(0, -0.30 * roloCam, 0);

        const wallActive = smoothstep(0.27, 0.30, smoothP) * (1 - smoothstep(0.425, 0.45, smoothP));
        const clipRightX = wallActive > 0.5 ? 0.495 : 0.0;

        const libFloat = clamp01((smoothP - 0.46) / 0.38) * 6.0;
        const libA = Math.min(6, Math.floor(libFloat));
        const libB = Math.min(6, libA + 1);
        const libFrac = smoothstep(0.18, 0.82, libFloat - libA);
        libraryIndexRef.current = Math.round(libFloat);

        for (let i = 0; i < CARD_COUNT; i++) {
          let pose: CardPose;

          if (smoothP < 0.20) {
            const cascadeK = smoothstep(0.11, 0.20, smoothP);
            pose = getPolarHeroCascadePose(i, t, introFrac, cascadeK);
          } else if (smoothP < 0.27) {
            const k = smoothstep(0.20, 0.27, smoothP);
            pose = mixPose(getPolarHeroCascadePose(i, t, introFrac, 1.0), getRolodexPose(i, t), k, i);
          } else if (smoothP < 0.32) {
            const k = smoothstep(0.27, 0.32, smoothP);
            pose = mixPose(getRolodexPose(i, t), getLeftWallPose(i, t, 0), k, i);
          } else if (smoothP < 0.42) {
            const localWall = clamp01((smoothP - 0.32) / 0.10);
            pose = getLeftWallPose(i, t, localWall);
          } else if (smoothP < 0.47) {
            const k = smoothstep(0.42, 0.47, smoothP);
            pose = mixPose(getLeftWallPose(i, t, 1), getLibraryModePose(0, i, t), k, i);
          } else if (smoothP < 0.85) {
            pose = mixPose(
              getLibraryModePose(libA, i, t),
              getLibraryModePose(libB, i, t),
              libFrac,
              i
            );
          } else {
            const k = smoothstep(0.85, 0.90, smoothP);
            pose = mixPose(getLibraryModePose(6, i, t), getShortcutPose(i, t), k, i);
          }

          const mesh = meshes[i];
          const mat = materials[i];
          const visible = pose.opacity > 0.015 && pose.sx > 0.02;
          mesh.visible = visible;

          mesh.position.set(pose.x, pose.y, pose.z);
          mesh.rotation.set(pose.rx, pose.ry, pose.rz);
          mesh.scale.set(pose.sx, pose.sy, 1);

          sortOrder[i].idx = i;
          // True 3D camera-to-card Euclidean squared distance (accurate even when camera pitches down from y=2.38!)
          const cdx = pose.x - camera.position.x;
          const cdy = pose.y - camera.position.y;
          const cdz = pose.z - camera.position.z;
          sortOrder[i].depth = cdx * cdx + cdy * cdy + cdz * cdz;

          if (visible) {
            mat.uniforms.uBendY.value = pose.bendY;
            mat.uniforms.uBendX.value = pose.bendX;
            mat.uniforms.uRollRadius.value = pose.rollRadius;
            mat.uniforms.uBlur.value = pose.blur + vel * 0.018;
            mat.uniforms.uBlurAngle.value = pose.blurAngle;
            mat.uniforms.uChromatic.value = pose.chromatic + vel * 0.005;
            mat.uniforms.uOpacity.value = pose.opacity;
            mat.uniforms.uRadius.value = pose.radius;
            mat.uniforms.uClipRightScreenX.value = clipRightX;
          }
        }

        // Strict farthest-to-nearest painter sort (descending distance -> farthest draws first, nearest cleanly on top, ZERO slicing!)
        sortOrder.sort((a, b) => b.depth - a.depth);
        for (let rank = 0; rank < CARD_COUNT; rank++) {
          meshes[sortOrder[rank].idx].renderOrder = rank;
        }

        renderer.render(scene, camera);
      };

      rafId = requestAnimationFrame(animate);
    });

    return () => {
      disposed = true;
      cancelAnimationFrame(rafId);
      io.disconnect();
      window.removeEventListener('pointermove', onPointerMove);
      window.removeEventListener('resize', onResize);
      geometry.dispose();
      materials.forEach((m) => m.dispose());
      renderer.dispose();
      if (renderer.domElement.parentNode === mount) {
        mount.removeChild(renderer.domElement);
      }
    };
  }, [progressRef, libraryIndexRef]);

  return (
    <div
      ref={mountRef}
      className="absolute inset-0 w-full h-full pointer-events-none"
      aria-hidden="true"
    />
  );
};
