import React, { useEffect, useRef } from 'react';
import * as THREE from 'three';
import { GLTFLoader } from 'three/examples/jsm/loaders/GLTFLoader.js';
import { buildPosterCanvases } from '../posterTextures';

function clamp01(v: number) {
  return Math.max(0, Math.min(1, v));
}

function smoothstep(a: number, b: number, x: number) {
  const t = clamp01((x - a) / (b - a));
  return t * t * (3 - 2 * t);
}

function createRoundedRectShape(w: number, h: number, r: number): THREE.Shape {
  const s = new THREE.Shape();
  const x = -w / 2;
  const y = -h / 2;
  s.moveTo(x + r, y);
  s.lineTo(x + w - r, y);
  s.quadraticCurveTo(x + w, y, x + w, y + r);
  s.lineTo(x + w, y + h - r);
  s.quadraticCurveTo(x + w, y + h, x + w - r, y + h);
  s.lineTo(x + r, y + h);
  s.quadraticCurveTo(x, y + h, x, y + h - r);
  s.lineTo(x, y + r);
  s.quadraticCurveTo(x, y, x + r, y);
  return s;
}

function buildAppleStudioEnv(renderer: THREE.WebGLRenderer): THREE.Texture {
  const pmrem = new THREE.PMREMGenerator(renderer);
  pmrem.compileEquirectangularShader();

  const env = new THREE.Scene();
  env.background = new THREE.Color('#eef0f4');

  const brightMat = new THREE.MeshBasicMaterial({ color: '#ffffff', side: THREE.DoubleSide });
  const softTop = new THREE.Mesh(new THREE.PlaneGeometry(20, 20), brightMat);
  softTop.position.set(0, 8, 2);
  softTop.rotation.x = Math.PI / 2;
  env.add(softTop);

  const softLeft = new THREE.Mesh(new THREE.PlaneGeometry(12, 16), brightMat);
  softLeft.position.set(-9, 1, 4);
  softLeft.rotation.y = Math.PI / 2.2;
  env.add(softLeft);

  const softRight = new THREE.Mesh(new THREE.PlaneGeometry(12, 16), brightMat);
  softRight.position.set(9, 1, 4);
  softRight.rotation.y = -Math.PI / 2.2;
  env.add(softRight);

  const negMat = new THREE.MeshBasicMaterial({ color: '#1b1f27', side: THREE.DoubleSide });
  const stripA = new THREE.Mesh(new THREE.PlaneGeometry(4.2, 18), negMat);
  stripA.position.set(-4.0, 0, 7.2);
  stripA.rotation.y = 0.45;
  env.add(stripA);

  const stripB = new THREE.Mesh(new THREE.PlaneGeometry(4.2, 18), negMat);
  stripB.position.set(4.0, 0, 7.2);
  stripB.rotation.y = -0.45;
  env.add(stripB);

  const floorNeg = new THREE.Mesh(new THREE.PlaneGeometry(24, 24), negMat);
  floorNeg.position.set(0, -8, 0);
  floorNeg.rotation.x = -Math.PI / 2;
  env.add(floorNeg);

  const rt = pmrem.fromScene(env, 0.025);
  pmrem.dispose();
  return rt.texture;
}

function buildOpalFilmScreenTexture(
  mode: 'opus-hero' | 'opus-grid',
  posters: HTMLCanvasElement[]
): THREE.CanvasTexture {
  const c = document.createElement('canvas');
  c.width = 580;
  c.height = 1240;
  const ctx = c.getContext('2d')!;

  ctx.fillStyle = '#000000';
  ctx.fillRect(0, 0, c.width, c.height);

  // Top Dynamic Island
  ctx.fillStyle = '#141418';
  ctx.beginPath();
  ctx.roundRect(c.width / 2 - 84, 28, 168, 42, 21);
  ctx.fill();
  ctx.strokeStyle = 'rgba(255,255,255,0.16)';
  ctx.lineWidth = 1.5;
  ctx.stroke();

  if (mode === 'opus-hero') {
    // Pure #000 Opus Film card framing real Opal footage
    ctx.save();
    ctx.beginPath();
    ctx.roundRect(30, 128, c.width - 60, 760, 28);
    ctx.clip();
    if (posters[2]) ctx.drawImage(posters[2], 30, 128, c.width - 60, 760);
    ctx.restore();
    ctx.strokeStyle = 'rgba(255,255,255,0.14)';
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.roundRect(30, 128, c.width - 60, 760, 28);
    ctx.stroke();

    ctx.fillStyle = '#F5F5F7';
    ctx.font = '600 32px "Inter Tight", sans-serif';
    ctx.textAlign = 'center';
    ctx.fillText('One tap on your mouse.', c.width / 2, 962);
    ctx.fillStyle = '#86868B';
    ctx.font = '500 24px "Inter Tight", sans-serif';
    ctx.fillText('Real Windows 11 apps · 60 FPS', c.width / 2, 1004);
    ctx.fillStyle = '#F5F5F7';
    ctx.font = '600 56px "Inter Tight", sans-serif';
    ctx.fillText('$0.00', c.width / 2, 1112);
    ctx.fillStyle = '#6E6E73';
    ctx.font = '500 18px "Inter Tight", sans-serif';
    ctx.fillText('DeskDive core by @lymvista', c.width / 2, 1152);
    ctx.textAlign = 'left';
  } else {
    ctx.fillStyle = '#86868B';
    ctx.font = '600 16px "Inter Tight", sans-serif';
    ctx.fillText('10 REAL LIVE DEMOS · 60 FPS', 38, 128);
    ctx.fillStyle = '#F5F5F7';
    ctx.font = '600 44px "Inter Tight", sans-serif';
    ctx.fillText('Zero mockups.', 36, 180);

    const cardW = 244;
    const cardH = 340;
    const drawFilmTile = (x: number, y: number, title: string, sub: string, pIdx: number) => {
      ctx.save();
      ctx.beginPath();
      ctx.roundRect(x, y, cardW, cardH, 22);
      ctx.clip();
      if (posters[pIdx % posters.length]) {
        ctx.drawImage(posters[pIdx % posters.length], x, y, cardW, cardH);
      }
      ctx.restore();
      ctx.strokeStyle = 'rgba(255,255,255,0.14)';
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.roundRect(x, y, cardW, cardH, 22);
      ctx.stroke();

      ctx.fillStyle = '#F5F5F7';
      ctx.font = '500 20px "Inter Tight", sans-serif';
      ctx.fillText(title, x + 6, y + cardH + 28);
      ctx.fillStyle = '#86868B';
      ctx.font = '400 16px "Inter Tight", sans-serif';
      ctx.fillText(sub, x + 6, y + cardH + 50);
    };

    drawFilmTile(34, 224, '02 · 30s Setup', '1-Click Popup', 1);
    drawFilmTile(302, 224, '03 · Downloads', '200 Files Sorted', 4);
    drawFilmTile(34, 654, '06 · 147 ms Shot', 'CF_DIB Clipboard', 6);
    drawFilmTile(302, 654, '09 · Agent MCP', '$0 Local Server', 7);
  }

  const tex = new THREE.CanvasTexture(c);
  tex.colorSpace = THREE.SRGBColorSpace;
  tex.anisotropy = 8;
  tex.needsUpdate = true;
  return tex;
}

function attachScreenMesh(phoneRoot: THREE.Group, screenTexture: THREE.Texture) {
  const sw = 1.74;
  const sh = 3.80;
  const screenShape = createRoundedRectShape(sw, sh, 0.24);
  const screenGeo = new THREE.ShapeGeometry(screenShape, 16);
  const uv = screenGeo.attributes.uv;
  const pos = screenGeo.attributes.position;
  for (let i = 0; i < pos.count; i++) {
    uv.setXY(i, (pos.getX(i) + sw / 2) / sw, (pos.getY(i) + sh / 2) / sh);
  }
  const screenMat = new THREE.MeshBasicMaterial({ map: screenTexture });
  const screenMesh = new THREE.Mesh(screenGeo, screenMat);
  screenMesh.position.z = 0.089;
  phoneRoot.add(screenMesh);
}

export const EveryDeviceSection: React.FC = () => {
  const sectionRef = useRef<HTMLDivElement>(null);
  const mountRef = useRef<HTMLDivElement>(null);
  const progressRef = useRef(0);
  const titleRef = useRef<HTMLDivElement>(null);
  const copyRef = useRef<HTMLDivElement>(null);
  const warpRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    let scheduled = false;
    const update = () => {
      scheduled = false;
      const el = sectionRef.current;
      if (!el) return;
      const rect = el.getBoundingClientRect();
      const total = Math.max(1, el.offsetHeight - window.innerHeight);
      const p = clamp01(-rect.top / total);
      progressRef.current = p;

      const warpOp = smoothstep(0.01, 0.05, p) * (1 - smoothstep(0.11, 0.18, p)) * 0.55;
      if (warpRef.current) {
        warpRef.current.style.opacity = warpOp.toFixed(3);
        warpRef.current.style.transform = `scale(${(0.95 + p * 3.4).toFixed(3)})`;
      }

      const textIn = smoothstep(0.46, 0.60, p) * (1 - smoothstep(0.93, 0.995, p));
      if (titleRef.current) {
        titleRef.current.style.opacity = textIn.toFixed(3);
        titleRef.current.style.transform = `translate3d(0, ${((1 - textIn) * 28).toFixed(1)}px, 0)`;
      }
      if (copyRef.current) {
        copyRef.current.style.opacity = textIn.toFixed(3);
        copyRef.current.style.transform = `translate3d(0, ${((1 - textIn) * 22).toFixed(1)}px, 0)`;
      }
    };
    const onScroll = () => {
      if (!scheduled) {
        scheduled = true;
        requestAnimationFrame(update);
      }
    };
    update();
    window.addEventListener('scroll', onScroll, { passive: true });
    window.addEventListener('resize', onScroll);
    return () => {
      window.removeEventListener('scroll', onScroll);
      window.removeEventListener('resize', onScroll);
    };
  }, []);

  useEffect(() => {
    const mount = mountRef.current;
    if (!mount) return;
    let disposed = false;
    let rafId = 0;
    let isVisible = false;

    const scene = new THREE.Scene();
    const camera = new THREE.PerspectiveCamera(
      32,
      mount.clientWidth / Math.max(1, mount.clientHeight),
      0.1,
      50
    );
    camera.position.set(0, 0, 10.6);

    const renderer = new THREE.WebGLRenderer({
      antialias: true,
      alpha: true,
      powerPreference: 'high-performance',
    });
    renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 1.5));
    renderer.setSize(mount.clientWidth, mount.clientHeight);
    renderer.outputColorSpace = THREE.SRGBColorSpace;
    renderer.toneMapping = THREE.ACESFilmicToneMapping;
    renderer.toneMappingExposure = 1.06;
    mount.appendChild(renderer.domElement);

    const io = new IntersectionObserver(
      ([entry]) => {
        isVisible = entry.isIntersecting;
      },
      { rootMargin: '250px 0px' }
    );
    io.observe(mount);

    const envTex = buildAppleStudioEnv(renderer);
    scene.environment = envTex;

    const key = new THREE.DirectionalLight('#ffffff', 1.8);
    key.position.set(4, 6, 8);
    scene.add(key);

    const rimLeft = new THREE.DirectionalLight('#f4f7ff', 1.2);
    rimLeft.position.set(-7, 2, 4);
    scene.add(rimLeft);

    const pointer = { x: 0, y: 0, tx: 0, ty: 0 };
    const onPointerMove = (e: PointerEvent) => {
      pointer.tx = (e.clientX / window.innerWidth - 0.5) * 2;
      pointer.ty = -(e.clientY / window.innerHeight - 0.5) * 2;
    };
    window.addEventListener('pointermove', onPointerMove, { passive: true });

    const onResize = () => {
      if (!mount || disposed) return;
      camera.aspect = mount.clientWidth / Math.max(1, mount.clientHeight);
      camera.updateProjectionMatrix();
      renderer.setSize(mount.clientWidth, mount.clientHeight);
    };
    window.addEventListener('resize', onResize);

    const loader = new GLTFLoader();

    Promise.all([
      buildPosterCanvases(),
      loader.loadAsync('/models/iphone_pro_studio.glb'),
    ]).then(([posters, gltf]) => {
      if (disposed) return;

      const gridTex = buildOpalFilmScreenTexture('opus-grid', posters);
      const heroTex = buildOpalFilmScreenTexture('opus-hero', posters);

      const makePhone = (tex: THREE.CanvasTexture) => {
        const root = new THREE.Group();
        const body = gltf.scene.clone(true);
        body.rotation.x = Math.PI * 0.5;
        root.add(body);
        attachScreenMesh(root, tex);
        return root;
      };

      const centerPhone = makePhone(heroTex);
      const leftPhone = makePhone(gridTex);
      const rightPhone = makePhone(gridTex);

      scene.add(leftPhone, rightPhone, centerPhone);

      centerPhone.position.set(0, 0, 0.55);
      centerPhone.scale.setScalar(1.0);
      leftPhone.visible = false;
      rightPhone.visible = false;
      renderer.render(scene, camera);

      let smoothP = progressRef.current;
      let lastNow = performance.now();
      let elapsed = 0;

      const animate = (now: number) => {
        if (disposed) return;
        rafId = requestAnimationFrame(animate);
        const dt = Math.min((now - lastNow) * 0.001, 0.05);
        lastNow = now;
        if (!isVisible) return;

        elapsed += dt;
        const diff = progressRef.current - smoothP;
        if (Math.abs(diff) > 0.32) {
          smoothP = progressRef.current;
        } else {
          const damp = 1 - Math.exp(-10 * dt);
          smoothP += diff * damp;
        }
        pointer.x += (pointer.tx - pointer.x) * (1 - Math.exp(-5 * dt));
        pointer.y += (pointer.ty - pointer.y) * (1 - Math.exp(-5 * dt));

        const emerge = smoothstep(-0.04, 0.14, smoothP);
        const fan = emerge * (1 - smoothstep(0.24, 0.45, smoothP));
        const hover = Math.sin(elapsed * 0.9) * 0.04;

        centerPhone.visible = true;
        centerPhone.position.set(0, hover, 0.85 + emerge * 0.3);
        centerPhone.rotation.set(-pointer.y * 0.05, pointer.x * 0.11 + (1 - emerge) * 0.35, 0);
        centerPhone.scale.setScalar((0.82 + emerge * 0.18) * (1.0 + fan * 0.02));

        leftPhone.visible = fan > 0.03;
        leftPhone.position.set(-fan * 3.45, hover * 0.7 - 0.03, -1.25 - (1 - fan) * 0.9);
        leftPhone.rotation.set(
          -pointer.y * 0.04 + 0.02,
          Math.PI * 0.74 * fan + pointer.x * 0.08,
          -0.025 * fan
        );
        leftPhone.scale.setScalar(0.95 + fan * 0.16);

        rightPhone.visible = fan > 0.03;
        rightPhone.position.set(fan * 3.45, -hover * 0.7 - 0.03, -1.35 - (1 - fan) * 0.9);
        rightPhone.rotation.set(
          -pointer.y * 0.04 + 0.02,
          -Math.PI * 0.44 * fan + pointer.x * 0.08,
          0.03 * fan
        );
        rightPhone.scale.setScalar(0.95 + fan * 0.16);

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
      envTex.dispose();
      renderer.dispose();
      if (renderer.domElement.parentNode === mount) {
        mount.removeChild(renderer.domElement);
      }
    };
  }, []);

  return (
    <section
      ref={sectionRef}
      className="relative w-full bg-[#f5f5f7]"
      style={{ height: '205vh' }}
    >
      <div className="sticky top-0 h-[100svh] w-full overflow-hidden">
        <div
          ref={warpRef}
          aria-hidden="true"
          className="pointer-events-none absolute inset-0 z-10 opacity-0 will-change-transform"
          style={{
            background:
              'conic-gradient(from 18deg at 50% 50%, #d8d8df 0deg, #f5f5f7 45deg, #273446 110deg, #f5f5f7 195deg, #1d1d1f 265deg, #f5f5f7 325deg, #d8d8df 360deg)',
            filter: 'blur(28px)',
            maskImage: 'radial-gradient(circle at 50% 50%, transparent 10%, black 46%, black 100%)',
            WebkitMaskImage: 'radial-gradient(circle at 50% 50%, transparent 10%, black 46%, black 100%)',
          }}
        />

        <div
          ref={titleRef}
          className="pointer-events-none absolute top-[96px] left-6 md:left-14 z-10 opacity-0 will-change-transform"
        >
          <h2 className="text-[clamp(3.6rem,6.6vw,5.9rem)] font-normal leading-[0.95] tracking-[-0.045em] text-[#1d1d1f]">
            Real proof
            <br />
            <span className="inline-flex items-center gap-3">
              <span aria-hidden="true">→</span>
              <span>in 60 FPS</span>
            </span>
          </h2>
        </div>

        <div ref={mountRef} className="absolute inset-0 w-full h-full z-20" />

        <div
          ref={copyRef}
          className="pointer-events-none absolute bottom-12 right-6 md:right-14 z-10 max-w-[275px] space-y-3.5 will-change-transform"
        >
          <p className="text-[13px] font-medium leading-[1.42] text-[#1d1d1f]">
            Captured directly on Windows 11 with ffmpeg gdigrab — zero simulated mockups.
          </p>
          <p className="text-[13px] font-medium leading-[1.42] text-[#1d1d1f]">
            Every film below plays in native 1080×1920 vertical cinema with Charon narration.
          </p>
        </div>
      </div>
    </section>
  );
};
