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

    const scene = new THREE.Scene();
    const camera = new THREE.PerspectiveCamera(
      38,
      mount.clientWidth / Math.max(1, mount.clientHeight),
      0.1,
      40
    );
    camera.position.set(0, 0, 9.4);

    const renderer = new THREE.WebGLRenderer({
      antialias: true,
      alpha: true,
      powerPreference: 'high-performance',
    });
    renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 1.5));
    renderer.setSize(mount.clientWidth, mount.clientHeight);
    renderer.outputColorSpace = THREE.SRGBColorSpace;
    mount.appendChild(renderer.domElement);

    let isVisible = false;
    const io = new IntersectionObserver(
      ([entry]) => {
        isVisible = entry.isIntersecting;
      },
      { rootMargin: '250px 0px' }
    );
    io.observe(mount);

    const onResize = () => {
      if (!mount || disposed) return;
      camera.aspect = mount.clientWidth / Math.max(1, mount.clientHeight);
      camera.updateProjectionMatrix();
      renderer.setSize(mount.clientWidth, mount.clientHeight);
    };
    window.addEventListener('resize', onResize);

    const cardCount = 12;
    const geo = new THREE.PlaneGeometry(1.12, 1.48, 8, 8);
    const meshes: THREE.Mesh[] = [];
    const mats: THREE.MeshBasicMaterial[] = [];

    buildThreePosterTextures().then((textures) => {
      if (disposed) return;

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

      let lastNow = performance.now();
      let elapsed = 0;
      const animate = (now: number) => {
        if (disposed) return;
        rafId = requestAnimationFrame(animate);
        const dt = Math.min((now - lastNow) * 0.001, 0.05);
        lastNow = now;
        if (!isVisible) return;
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
      rafId = requestAnimationFrame(animate);
    });

    return () => {
      disposed = true;
      cancelAnimationFrame(rafId);
      io.disconnect();
      window.removeEventListener('resize', onResize);
      geo.dispose();
      mats.forEach((m) => m.dispose());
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
        <h2 className="text-[clamp(3.6rem,7.2vw,6.8rem)] font-normal leading-[0.94] tracking-[-0.045em] text-[#1d1d1f]">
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
                <span className="pm-bracket-word">work</span>
                <span className="pm-bracket-word">work</span>
                <span className="pm-bracket-word">work</span>
              </span>
            </span>
            <span>)</span>
          </span>
        </h2>

        <p className="mt-7 text-[14px] font-medium text-[#1d1d1f]">
          30-second popup setup. $0.00 local & MCP modes. MIT / Apache-2.0 open source.
        </p>

        <div className="mt-9 flex flex-wrap items-center justify-center gap-3">
          <button
            type="button"
            onClick={onOpenDownload}
            className="inline-flex items-center gap-2.5 px-6 py-3.5 rounded-full bg-[#1d1d1f] text-white text-[14px] font-medium hover:bg-black transition-colors cursor-pointer"
          >
            <span>Download Opal-Setup.exe</span>
            <span aria-hidden="true">→</span>
          </button>

          <button
            type="button"
            onClick={onOpenArchitecture}
            className="inline-flex items-center gap-2.5 px-6 py-3.5 rounded-full bg-white text-[#1d1d1f] text-[14px] font-medium border border-[#e5e5ea] shadow-[0_2px_10px_rgba(0,0,0,0.04)] hover:border-[#1d1d1f]/30 transition-colors cursor-pointer"
          >
            <span>Read architecture & specs</span>
            <span aria-hidden="true">→</span>
          </button>
        </div>
      </div>
    </section>
  );
};
