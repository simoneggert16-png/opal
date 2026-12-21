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
  uniform vec2 uResolution;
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
      col += vec3(1.0, 0.9, 0.78) * (streak + halo);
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

  const modeRef = useRef<number>(3);
  const amountRef = useRef<number>(0.84);
  const activeRef = useRef<boolean>(active);
  activeRef.current = active;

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

    const scene = new THREE.Scene();
    const camera = new THREE.OrthographicCamera(-1, 1, 1, -1, 0, 1);

    const renderer = new THREE.WebGLRenderer({ antialias: true, powerPreference: 'high-performance' });
    const dpr = Math.min(window.devicePixelRatio || 1, 1.5);
    renderer.setPixelRatio(dpr);
    renderer.setSize(mount.clientWidth, mount.clientHeight);
    renderer.outputColorSpace = THREE.SRGBColorSpace;
    mount.appendChild(renderer.domElement);

    let inViewport = false;
    const io = new IntersectionObserver(
      ([entry]) => {
        inViewport = entry.isIntersecting;
      },
      { rootMargin: '200px 0px' }
    );
    io.observe(mount);

    const pointer = new THREE.Vector2(0, 0);
    const targetPointer = new THREE.Vector2(0, 0);
    const onPointerMove = (e: PointerEvent) => {
      const rect = mount.getBoundingClientRect();
      if (e.clientY >= rect.top && e.clientY <= rect.bottom) {
        targetPointer.x = ((e.clientX - rect.left) / rect.width - 0.5) * 2;
        targetPointer.y = -((e.clientY - rect.top) / rect.height - 0.5) * 2;
      }
    };
    window.addEventListener('pointermove', onPointerMove, { passive: true });

    const resolution = new THREE.Vector2(mount.clientWidth * dpr, mount.clientHeight * dpr);
    const onResize = () => {
      if (!mount) return;
      renderer.setSize(mount.clientWidth, mount.clientHeight);
      resolution.set(mount.clientWidth * dpr, mount.clientHeight * dpr);
    };
    window.addEventListener('resize', onResize);

    buildPosterCanvases().then((canvases) => {
      if (disposed) return;

      const collage = document.createElement('canvas');
      collage.width = 2160;
      collage.height = 1600;
      const ctx = collage.getContext('2d')!;
      ctx.fillStyle = '#000000';
      ctx.fillRect(0, 0, collage.width, collage.height);

      const gutter = 34;
      const colW = (collage.width - gutter * 2) / 3;
      const rowH = (collage.height - gutter * 2) / 2;

      const cols: Array<{ posters: [number, number]; yOff: number }> = [
        { posters: [2, 13], yOff: 90 },
        { posters: [5, 16], yOff: -120 },
        { posters: [8, 19], yOff: 40 },
      ];

      cols.forEach((col, ci) => {
        const x = ci * (colW + gutter);
        for (let rep = -1; rep <= 1; rep++) {
          const baseY = rep * collage.height + col.yOff;
          const pA = canvases[col.posters[0]];
          const pB = canvases[col.posters[1]];
          if (pA) ctx.drawImage(pA, x, baseY, colW, rowH);
          if (pB) ctx.drawImage(pB, x, baseY + rowH + gutter, colW, rowH);
        }
      });

      const tex = new THREE.CanvasTexture(collage);
      tex.colorSpace = THREE.SRGBColorSpace;
      tex.wrapS = THREE.ClampToEdgeWrapping;
      tex.wrapT = THREE.RepeatWrapping;
      tex.minFilter = THREE.LinearFilter;
      tex.magFilter = THREE.LinearFilter;

      const uniforms = {
        uTexture: { value: tex },
        uTime: { value: 0 },
        uMode: { value: modeRef.current },
        uAmount: { value: amountRef.current },
        uPointer: { value: pointer },
        uResolution: { value: resolution },
      };

      const material = new THREE.ShaderMaterial({
        vertexShader,
        fragmentShader,
        uniforms,
      });

      const quad = new THREE.Mesh(new THREE.PlaneGeometry(2, 2), material);
      scene.add(quad);

      const start = performance.now();
      const renderLoop = (now: number) => {
        if (disposed) return;
        rafId = requestAnimationFrame(renderLoop);
        if (!inViewport || !activeRef.current) return;
        uniforms.uTime.value = (now - start) * 0.001;
        uniforms.uMode.value += (modeRef.current - uniforms.uMode.value) * 0.14;
        uniforms.uAmount.value += (amountRef.current - uniforms.uAmount.value) * 0.14;
        pointer.lerp(targetPointer, 0.06);
        renderer.render(scene, camera);
      };
      rafId = requestAnimationFrame(renderLoop);
    });

    return () => {
      disposed = true;
      cancelAnimationFrame(rafId);
      io.disconnect();
      window.removeEventListener('pointermove', onPointerMove);
      window.removeEventListener('resize', onResize);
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
    <div className="relative w-full h-[100svh] min-h-[680px] overflow-hidden bg-black select-none">
      <div ref={mountRef} className="absolute inset-0 w-full h-full" />

      <div className="pointer-events-none absolute top-[62px] left-[38px] z-10">
        <h2 className="text-[clamp(4.0rem,7.2vw,6.8rem)] font-normal leading-[0.92] tracking-[-0.045em] text-white/90 drop-shadow-[0_6px_30px_rgba(0,0,0,0.45)]">
          Liquid
          <br />
          refraction
        </h2>
      </div>

      <div className="absolute bottom-7 left-7 z-20 flex flex-wrap items-center gap-3">
        <div
          className="flex items-center p-[5px] rounded-full border border-white/25 shadow-[0_8px_32px_rgba(0,0,0,0.18)]"
          style={{
            background: 'rgba(245, 245, 247, 0.34)',
            backdropFilter: 'blur(22px) saturate(160%)',
            WebkitBackdropFilter: 'blur(22px) saturate(160%)',
          }}
        >
          {modes.map((m) => {
            const active = mode === m.id;
            return (
              <button
                key={m.id}
                type="button"
                onClick={() => setMode(m.id)}
                className={`px-4 py-[7px] rounded-full text-[14px] font-medium transition-all duration-200 cursor-pointer ${
                  active
                    ? 'bg-black/55 text-white shadow-sm'
                    : 'text-[#1d1d1f]/80 hover:text-[#1d1d1f]'
                }`}
              >
                {m.label}
              </button>
            );
          })}
        </div>

        <div
          className="flex items-center gap-3.5 px-5 py-[11px] rounded-full border border-white/25 shadow-[0_8px_32px_rgba(0,0,0,0.18)]"
          style={{
            background: 'rgba(245, 245, 247, 0.34)',
            backdropFilter: 'blur(22px) saturate(160%)',
            WebkitBackdropFilter: 'blur(22px) saturate(160%)',
          }}
        >
          <span className="text-[14px] font-medium text-[#1d1d1f]/80">Refraction</span>
          <input
            type="range"
            min={0}
            max={200}
            value={amount}
            onChange={(e) => setAmount(Number(e.target.value))}
            aria-label="Liquid glass refraction amount"
            className="pm-range w-28"
          />
          <span className="tabular text-[13px] font-medium text-[#1d1d1f]/90 w-10 text-right">
            {amount}%
          </span>
        </div>
      </div>
    </div>
  );
};
