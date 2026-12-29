import React, { useEffect, useRef, useState } from 'react';
import * as THREE from 'three';
import { buildPosterCanvases } from '../posterTextures';

export type DistortMode = 'off' | 'flare' | 'prism' | 'bend';

const vertexShader = /* glsl */ `
  varying vec2 vUv;
  void main() {
    vUv = uv;
    gl_Position = vec4(position.xy, 0.0, 1.0);
  }
`;

const fragmentShader = /* glsl */ `
  precision highp float;

  uniform sampler2D uTexture;
  uniform float uTime;
  uniform float uMode;   // 0=off, 1=flare, 2=prism, 3=bend
  uniform float uAmount; // 0.0 .. 2.0
  uniform vec2 uPointer;
  varying vec2 vUv;

  vec3 sampleCollage(vec2 uv) {
    vec2 wuv = vec2(clamp(uv.x, 0.001, 0.999), fract(uv.y));
    return texture2D(uTexture, wuv).rgb;
  }

  void main() {
    vec2 uv = vUv;
    vec2 p = (uv - 0.5) * 2.0;
    float amt = uAmount;
    vec3 col = vec3(0.0);

    vec2 ptr = uPointer * 0.035 * amt;

    if (uMode < 0.5) {
      col = sampleCollage(uv + vec2(0.0, uTime * 0.014));
    } else if (uMode < 1.5) {
      float r = length(p);
      vec2 radial = p * (1.0 - 0.14 * amt * r * r);
      vec2 baseUv = radial * 0.5 + 0.5 + ptr + vec2(0.0, uTime * 0.015);
      float ca = 0.008 * amt * (0.35 + r);
      col.r = sampleCollage(baseUv + vec2(ca, 0.0)).r;
      col.g = sampleCollage(baseUv).g;
      col.b = sampleCollage(baseUv - vec2(ca, 0.0)).b;

      float streak = exp(-abs(p.y - ptr.y * 2.0) * 6.5) * 0.24 * amt;
      float halo = exp(-r * 2.4) * 0.28 * amt;
      col += vec3(0.88, 0.95, 1.0) * (streak + halo);
    } else if (uMode < 2.5) {
      float ribs = 14.0;
      float cell = floor(uv.x * ribs);
      float local = fract(uv.x * ribs) - 0.5;
      float disp = local * 0.055 * amt * (1.0 + 0.2 * sin(uTime * 0.8 + cell));
      vec2 baseUv = vec2(uv.x + disp, uv.y + uTime * 0.015) + ptr;
      float split = 0.016 * amt * (0.4 + abs(local));
      col.r = sampleCollage(baseUv + vec2(split, split * 0.35)).r;
      col.g = sampleCollage(baseUv).g;
      col.b = sampleCollage(baseUv - vec2(split, -split * 0.35)).b;
      col += smoothstep(0.45, 0.5, abs(local)) * 0.07 * amt;
    } else {
      float y2 = p.y * p.y;
      float x2 = p.x * p.x;
      float curveX = p.x * (1.0 + 0.56 * amt * (0.48 - y2));
      float curveY = p.y * (1.0 - 0.24 * amt * x2);
      vec2 bent = vec2(curveX, curveY) * 0.5 + 0.5 + ptr;
      bent.y += uTime * 0.014;

      float edgeFactor = clamp(abs(p.x) * 0.6 + abs(p.y) * 0.5, 0.0, 1.0);
      float ca = 0.0085 * amt * edgeFactor * edgeFactor;
      col.r = sampleCollage(bent + vec2(ca, ca * 0.25)).r;
      col.g = sampleCollage(bent).g;
      col.b = sampleCollage(bent - vec2(ca, -ca * 0.25)).b;
    }

    gl_FragColor = vec4(col, 1.0);
  }
`;

export const DistortShaderStage: React.FC<{ active?: boolean }> = ({ active = true }) => {
  const mountRef = useRef<HTMLDivElement>(null);
  const [mode, setMode] = useState<DistortMode>('bend');
  const [amount, setAmount] = useState<number>(84);
  const [webglFallback, setWebglFallback] = useState(false);

  const modeRef = useRef<number>(3);
  const amountRef = useRef<number>(0.84);
  const activeRef = useRef<boolean>(active);
  const syncLoopRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    activeRef.current = active;
    syncLoopRef.current?.();
  }, [active]);

  useEffect(() => {
    const map: Record<DistortMode, number> = { off: 0, flare: 1, prism: 2, bend: 3 };
    modeRef.current = map[mode];
  }, [mode]);

  useEffect(() => {
    amountRef.current = amount / 100;
  }, [amount]);

  useEffect(() => {
    const mount = mountRef.current;
    if (!mount) return;
    let disposed = false;
    let rafId = 0;
    let inViewport = false;
    let contextLost = false;
    let ready = false;

    const scene = new THREE.Scene();
    const camera = new THREE.OrthographicCamera(-1, 1, 1, -1, 0, 1);

    let renderer: THREE.WebGLRenderer;
    try {
      renderer = new THREE.WebGLRenderer({ antialias: true, powerPreference: 'high-performance' });
    } catch {
      setWebglFallback(true);
      return;
    }

    const applySize = () => {
      if (!mount || disposed) return;
      const dpr = Math.min(window.devicePixelRatio || 1, 1.5);
      renderer.setPixelRatio(dpr);
      renderer.setSize(mount.clientWidth, Math.max(1, mount.clientHeight));
    };

    renderer.outputColorSpace = THREE.SRGBColorSpace;
    applySize();
    mount.appendChild(renderer.domElement);

    let tex: THREE.CanvasTexture | null = null;
    let material: THREE.ShaderMaterial | null = null;
    let geometry: THREE.PlaneGeometry | null = null;

    const pointer = new THREE.Vector2(0, 0);
    const targetPointer = new THREE.Vector2(0, 0);

    let lastNow = 0;
    let elapsed = 0;

    const renderLoop = (now: number) => {
      if (disposed || !ready || !inViewport || !activeRef.current || document.hidden || contextLost) {
        rafId = 0;
        lastNow = 0;
        return;
      }
      rafId = requestAnimationFrame(renderLoop);

      const dt = lastNow > 0 ? Math.min((now - lastNow) * 0.001, 0.05) : 0.016;
      lastNow = now;
      elapsed += dt;

      if (material) {
        const k = 1 - Math.exp(-9 * dt);
        const pk = 1 - Math.exp(-4.5 * dt);
        material.uniforms.uTime.value = elapsed;
        material.uniforms.uMode.value += (modeRef.current - material.uniforms.uMode.value) * k;
        material.uniforms.uAmount.value += (amountRef.current - material.uniforms.uAmount.value) * k;
        pointer.lerp(targetPointer, pk);
      }

      renderer.render(scene, camera);
    };

    const syncLoop = () => {
      const shouldRun = !disposed && ready && inViewport && activeRef.current && !document.hidden && !contextLost;
      if (shouldRun && rafId === 0) {
        lastNow = 0;
        rafId = requestAnimationFrame(renderLoop);
      } else if (!shouldRun && rafId !== 0) {
        cancelAnimationFrame(rafId);
        rafId = 0;
        lastNow = 0;
      }
    };
    syncLoopRef.current = syncLoop;

    const io = new IntersectionObserver(
      ([entry]) => {
        inViewport = entry.isIntersecting;
        syncLoop();
      },
      { rootMargin: '200px 0px' }
    );
    io.observe(mount);

    const onVisibility = () => syncLoop();
    document.addEventListener('visibilitychange', onVisibility);

    const onPointerMove = (e: PointerEvent) => {
      if (!inViewport || !activeRef.current) return;
      const rect = mount.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) return;
      targetPointer.x = ((e.clientX - rect.left) / rect.width - 0.5) * 2;
      targetPointer.y = -((e.clientY - rect.top) / rect.height - 0.5) * 2;
    };
    mount.addEventListener('pointermove', onPointerMove, { passive: true });

    const onContextLost = (e: Event) => {
      e.preventDefault();
      contextLost = true;
      syncLoop();
    };
    const onContextRestored = () => {
      contextLost = false;
      syncLoop();
    };
    renderer.domElement.addEventListener('webglcontextlost', onContextLost);
    renderer.domElement.addEventListener('webglcontextrestored', onContextRestored);

    window.addEventListener('resize', applySize);

    buildPosterCanvases().then((canvases) => {
      if (disposed || canvases.length === 0) return;

      const collage = document.createElement('canvas');
      collage.width = 2160;
      collage.height = 1600;
      const ctx = collage.getContext('2d');
      if (!ctx) return;

      ctx.fillStyle = '#090a0f';
      ctx.fillRect(0, 0, collage.width, collage.height);

      const gutter = 34;
      const colW = (collage.width - gutter * 2) / 3;
      const rowH = (collage.height - gutter * 2) / 2;

      const cols: Array<{ posters: [number, number]; yOff: number }> = [
        { posters: [2, 4], yOff: 90 },
        { posters: [5, 7], yOff: -120 },
        { posters: [8, 10], yOff: 40 },
      ];

      cols.forEach((col, ci) => {
        const x = ci * (colW + gutter);
        const pA = canvases[col.posters[0] % canvases.length];
        const pB = canvases[col.posters[1] % canvases.length];
        for (let rep = -1; rep <= 1; rep++) {
          const baseY = rep * collage.height + col.yOff;
          if (pA) ctx.drawImage(pA, x, baseY, colW, rowH);
          if (pB) ctx.drawImage(pB, x, baseY + rowH + gutter, colW, rowH);
        }
      });

      if (disposed) return;

      tex = new THREE.CanvasTexture(collage);
      tex.colorSpace = THREE.SRGBColorSpace;
      tex.wrapS = THREE.ClampToEdgeWrapping;
      tex.wrapT = THREE.RepeatWrapping;
      tex.minFilter = THREE.LinearFilter;
      tex.magFilter = THREE.LinearFilter;

      material = new THREE.ShaderMaterial({
        vertexShader,
        fragmentShader,
        uniforms: {
          uTexture: { value: tex },
          uTime: { value: 0 },
          uMode: { value: modeRef.current },
          uAmount: { value: amountRef.current },
          uPointer: { value: pointer },
        },
      });

      geometry = new THREE.PlaneGeometry(2, 2);
      const quad = new THREE.Mesh(geometry, material);
      scene.add(quad);
      ready = true;

      renderer.render(scene, camera);
      syncLoop();
    });

    return () => {
      disposed = true;
      syncLoopRef.current = null;
      if (rafId !== 0) cancelAnimationFrame(rafId);
      io.disconnect();
      document.removeEventListener('visibilitychange', onVisibility);
      mount.removeEventListener('pointermove', onPointerMove);
      renderer.domElement.removeEventListener('webglcontextlost', onContextLost);
      renderer.domElement.removeEventListener('webglcontextrestored', onContextRestored);
      window.removeEventListener('resize', applySize);
      tex?.dispose();
      material?.dispose();
      geometry?.dispose();
      renderer.dispose();
      if (renderer.domElement.parentNode === mount) {
        mount.removeChild(renderer.domElement);
      }
    };
  }, []);

  const modes: { id: DistortMode; label: string }[] = [
    { id: 'off', label: 'Off' },
    { id: 'flare', label: 'Specular' },
    { id: 'prism', label: 'Prism' },
    { id: 'bend', label: 'Liquid Glass' },
  ];

  return (
    <div className="relative w-full h-[100svh] min-h-[680px] overflow-hidden bg-[#090a0f] select-none">
      {webglFallback ? (
        <img
          src="/opal/v4/v4_01_hero.jpg"
          alt="Opal Liquid Glass surface preview"
          className="absolute inset-0 w-full h-full object-cover opacity-75"
        />
      ) : (
        <div ref={mountRef} className="absolute inset-0 w-full h-full" />
      )}

      <div className="pointer-events-none absolute top-[62px] left-6 sm:left-[38px] z-10">
        <h2 className="text-[clamp(3.2rem,7.2vw,6.8rem)] font-normal leading-[0.92] tracking-[-0.045em] text-white drop-shadow-[0_6px_30px_rgba(0,0,0,0.55)]">
          Liquid
          <br />
          refraction
        </h2>
      </div>

      <div className="absolute bottom-7 left-5 right-5 sm:left-7 sm:right-auto z-20 flex flex-wrap items-center gap-3">
        <div
          className="flex flex-wrap items-center p-[5px] rounded-full bg-[#090a0f]/80 border border-white/20 shadow-[0_8px_32px_rgba(0,0,0,0.35)] backdrop-blur-xl"
          role="group"
          aria-label="Liquid refraction shader mode"
        >
          {modes.map((m) => {
            const isActive = mode === m.id;
            return (
              <button
                key={m.id}
                type="button"
                aria-pressed={isActive}
                onClick={() => setMode(m.id)}
                className={`px-4 py-[7px] rounded-full text-[14px] font-medium transition-all duration-200 cursor-pointer ${
                  isActive
                    ? 'bg-white text-[#090a0f] shadow-sm'
                    : 'text-white/80 hover:text-white'
                }`}
              >
                {m.label}
              </button>
            );
          })}
        </div>

        <div className="flex items-center gap-3.5 px-5 py-[11px] rounded-full bg-[#090a0f]/80 border border-white/20 shadow-[0_8px_32px_rgba(0,0,0,0.35)] backdrop-blur-xl">
          <span className="text-[14px] font-medium text-white/80">Refraction</span>
          <input
            type="range"
            min={0}
            max={200}
            value={amount}
            onChange={(e) => setAmount(Number(e.target.value))}
            aria-label="Liquid glass refraction amount"
            className="pm-range pm-range--dark w-28"
          />
          <span className="tabular text-[13px] font-medium text-white w-10 text-right">
            {amount}%
          </span>
        </div>
      </div>
    </div>
  );
};
