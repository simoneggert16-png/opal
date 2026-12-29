import React, { useEffect, useRef } from 'react';
import * as THREE from 'three';
import { buildThreePosterTextures } from '../posterTextures';

interface FinalOrbitCtaProps {
  onOpenDownload: () => void;
  onOpenArchitecture: () => void;
}

export const FinalOrbitCta: React.FC<FinalOrbitCtaProps> = ({
  onOpenDownload,
  onOpenArchitecture,
}) => {
  const mountRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const mount = mountRef.current;
    if (!mount) return;
    let disposed = false;
    let rafId = 0;
    let isVisible = false;
    let contextLost = false;
    let ready = false;

    const scene = new THREE.Scene();
    const camera = new THREE.PerspectiveCamera(
      38,
      mount.clientWidth / Math.max(1, mount.clientHeight),
      0.1,
      40
    );
    camera.position.set(0, 0, 9.4);

    let renderer: THREE.WebGLRenderer;
    try {
      renderer = new THREE.WebGLRenderer({
        antialias: true,
        alpha: true,
        powerPreference: 'high-performance',
      });
    } catch {
      return;
    }

    const applySize = () => {
      if (!mount || disposed) return;
      const w = mount.clientWidth;
      const h = Math.max(1, mount.clientHeight);
      camera.aspect = w / h;
      camera.updateProjectionMatrix();
      renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 1.5));
      renderer.setSize(w, h);
    };

    renderer.outputColorSpace = THREE.SRGBColorSpace;
    applySize();
    mount.appendChild(renderer.domElement);

    const cardCount = 12;
    const geo = new THREE.PlaneGeometry(1.12, 1.48, 1, 1);
    const meshes: THREE.Mesh[] = [];
    const mats: THREE.MeshBasicMaterial[] = [];
    let ownedTextures: THREE.CanvasTexture[] = [];

    let lastNow = 0;
    let elapsed = 0;

    const animate = (now: number) => {
      if (disposed || !ready || !isVisible || document.hidden || contextLost) {
        rafId = 0;
        lastNow = 0;
        return;
      }
      rafId = requestAnimationFrame(animate);

      const dt = lastNow > 0 ? Math.min((now - lastNow) * 0.001, 0.05) : 0.016;
      lastNow = now;
      elapsed += dt;
      const t = elapsed;

      for (let i = 0; i < cardCount; i++) {
        const ang = (i / cardCount) * Math.PI * 2 - t * 0.14;
        const rx = 5.45;
        const ry = 3.18;
        const m = meshes[i];
        m.position.set(
          Math.cos(ang) * rx,
          Math.sin(ang) * ry - 0.15,
          Math.sin(ang * 2) * 0.55 - 0.4 + i * 0.04
        );
        m.rotation.set(
          Math.sin(ang) * 0.14,
          Math.cos(ang) * 0.18,
          ang + Math.PI * 0.5
        );
      }

      renderer.render(scene, camera);
    };

    const syncLoop = () => {
      const shouldRun = !disposed && ready && isVisible && !document.hidden && !contextLost;
      if (shouldRun && rafId === 0) {
        lastNow = 0;
        rafId = requestAnimationFrame(animate);
      } else if (!shouldRun && rafId !== 0) {
        cancelAnimationFrame(rafId);
        rafId = 0;
        lastNow = 0;
      }
    };

    const io = new IntersectionObserver(
      ([entry]) => {
        isVisible = entry.isIntersecting;
        syncLoop();
      },
      { rootMargin: '250px 0px' }
    );
    io.observe(mount);

    const onVisibility = () => syncLoop();
    document.addEventListener('visibilitychange', onVisibility);
    window.addEventListener('resize', applySize);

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

    buildThreePosterTextures().then((textures) => {
      if (disposed) {
        textures.forEach((t) => t.dispose());
        return;
      }
      if (textures.length === 0) return;

      ownedTextures = textures;

      for (let i = 0; i < cardCount; i++) {
        const mat = new THREE.MeshBasicMaterial({
          map: textures[i % textures.length],
          side: THREE.DoubleSide,
        });
        mats.push(mat);
        const mesh = new THREE.Mesh(geo, mat);
        scene.add(mesh);
        meshes.push(mesh);
      }

      ready = true;
      syncLoop();
    });

    return () => {
      disposed = true;
      if (rafId !== 0) cancelAnimationFrame(rafId);
      io.disconnect();
      document.removeEventListener('visibilitychange', onVisibility);
      window.removeEventListener('resize', applySize);
      renderer.domElement.removeEventListener('webglcontextlost', onContextLost);
      renderer.domElement.removeEventListener('webglcontextrestored', onContextRestored);
      geo.dispose();
      mats.forEach((m) => m.dispose());
      ownedTextures.forEach((t) => t.dispose());
      ownedTextures = [];
      renderer.dispose();
      if (renderer.domElement.parentNode === mount) {
        mount.removeChild(renderer.domElement);
      }
    };
  }, []);

  return (
    <section className="relative w-full h-[94svh] min-h-[680px] flex items-center justify-center overflow-hidden bg-[#f5f5f7]">
      <div
        ref={mountRef}
        className="pointer-events-none absolute inset-0 w-full h-full"
        aria-hidden="true"
      />

      <div className="relative z-10 text-center px-6 max-w-[920px]">
        <h2 className="text-[clamp(3.0rem,7.2vw,6.8rem)] font-normal leading-[0.94] tracking-[-0.045em] text-[#1d1d1f]">
          Download once.
          <br />
          Let Windows
          <br />
          do the{' '}
          <span className="inline-flex items-baseline">
            <span>(</span>
            <span className="pm-bracket-marquee pm-bracket-marquee--wide">
              <span className="pm-bracket-track">
                <span className="pm-bracket-word">work</span>
                <span className="pm-bracket-word" aria-hidden="true">work</span>
                <span className="pm-bracket-word" aria-hidden="true">work</span>
                <span className="pm-bracket-word" aria-hidden="true">work</span>
              </span>
            </span>
            <span>)</span>
          </span>
        </h2>

        <p className="mt-7 text-[14px] font-medium text-[#1d1d1f]">
          30-second popup setup. $0.00 local &amp; MCP modes. MIT / Apache-2.0 open source.
        </p>

        <div className="mt-9 flex flex-wrap items-center justify-center gap-3">
          <button
            type="button"
            onClick={onOpenDownload}
            className="inline-flex items-center gap-2.5 px-6 py-3.5 rounded-full bg-[#1d1d1f] text-white text-[14px] font-medium hover:bg-black transition-colors cursor-pointer"
          >
            <span>Download Opal v2.0</span>
            <span aria-hidden="true">→</span>
          </button>

          <button
            type="button"
            onClick={onOpenArchitecture}
            className="inline-flex items-center gap-2.5 px-6 py-3.5 rounded-full bg-white text-[#1d1d1f] text-[14px] font-medium border border-[#e5e5ea] shadow-[0_2px_10px_rgba(0,0,0,0.04)] hover:border-[#1d1d1f]/30 transition-colors cursor-pointer"
          >
            <span>Read architecture &amp; specs</span>
            <span aria-hidden="true">→</span>
          </button>
        </div>
      </div>
    </section>
  );
};
