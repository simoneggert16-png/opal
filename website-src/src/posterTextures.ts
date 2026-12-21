import * as THREE from 'three';

export interface PosterSpec {
  id: string;
  label: string;
  photoUrl: string;
  bg: string;
  renderOverlay: (ctx: CanvasRenderingContext2D, w: number, h: number, img: HTMLImageElement | null) => void;
}

function drawCover(ctx: CanvasRenderingContext2D, img: HTMLImageElement, x: number, y: number, w: number, h: number) {
  const ir = img.width / img.height;
  const tr = w / h;
  let sx = 0;
  let sy = 0;
  let sw = img.width;
  let sh = img.height;
  if (ir > tr) {
    sw = img.height * tr;
    sx = (img.width - sw) * 0.5;
  } else {
    sh = img.width / tr;
    sy = (img.height - sh) * 0.5;
  }
  ctx.drawImage(img, sx, sy, sw, sh, x, y, w, h);
}

/**
 * 9 Swiss-Apple Editorial 600x800 3D Card Textures for Opal's 36-Card WebGL2 Ring:
 * Combines real Opal Windows 11 Dynamic Island / Setup Popup / Live Desktop captures
 * with Premotio's tactile architectural Swiss poster typography.
 */
export const POSTER_SPECS: PosterSpec[] = [
  {
    id: 'opal-island-deck',
    label: 'Liquid Glass Island',
    photoUrl: '/opal/island_expanded.png',
    bg: '#101013',
    renderOverlay: (ctx, w, h, img) => {
      ctx.fillStyle = '#0D0D10';
      ctx.fillRect(0, 0, w, h);
      if (img) {
        ctx.save();
        ctx.beginPath();
        ctx.roundRect(36, 176, w - 72, 470, 28);
        ctx.clip();
        drawCover(ctx, img, 36, 176, w - 72, 470);
        ctx.restore();
      }
      ctx.fillStyle = '#F5F5F7';
      ctx.font = '500 108px "Inter Tight", sans-serif';
      ctx.fillText('OPAL', 40, 128);
      ctx.fillStyle = 'rgba(245,245,247,0.62)';
      ctx.font = '500 17px "Inter Tight", sans-serif';
      ctx.fillText('60 FPS DYNAMIC ISLAND · WINDOWS 11', 44, h - 78);
      ctx.fillStyle = '#F5F5F7';
      ctx.font = '500 22px "Inter Tight", sans-serif';
      ctx.fillText('.NET 10 + PURE RUST CORE', 44, h - 46);
    },
  },
  {
    id: 'opal-setup-popup',
    label: '30-Second Setup',
    photoUrl: '/opal/setup_free.png',
    bg: '#EAE8E3',
    renderOverlay: (ctx, w, h, img) => {
      ctx.fillStyle = '#ECEAE4';
      ctx.fillRect(0, 0, w, h);
      ctx.strokeStyle = 'rgba(29,29,31,0.12)';
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.moveTo(0, 206);
      ctx.lineTo(w, 206);
      ctx.stroke();

      ctx.fillStyle = '#141416';
      ctx.font = '600 76px "Inter Tight", sans-serif';
      ctx.fillText('30s', 42, 102);
      ctx.fillText('Setup.', 42, 174);

      if (img) {
        ctx.save();
        ctx.beginPath();
        ctx.roundRect(42, 236, w - 84, 516, 22);
        ctx.clip();
        drawCover(ctx, img, 42, 236, w - 84, 516);
        ctx.restore();
      }
    },
  },
  {
    id: 'opal-live-paint',
    label: 'Native Win32 Execution',
    photoUrl: '/opal/demo_paint.jpg',
    bg: '#090A0D',
    renderOverlay: (ctx, w, h, img) => {
      ctx.fillStyle = '#090A0D';
      ctx.fillRect(0, 0, w, h);
      if (img) {
        ctx.save();
        ctx.beginPath();
        ctx.roundRect(28, 32, w - 56, 520, 22);
        ctx.clip();
        drawCover(ctx, img, 28, 32, w - 56, 520);
        ctx.restore();
      }
      ctx.fillStyle = '#F5F5F7';
      ctx.font = '500 78px "Inter Tight", sans-serif';
      ctx.fillText('0.0 px', 40, h - 132);
      ctx.fillStyle = 'rgba(245,245,247,0.68)';
      ctx.font = '400 18px "Inter Tight", sans-serif';
      ctx.fillText('PERMONITORV2 MIXED-DPI ACCURACY', 42, h - 84);
      ctx.fillText('3440×1440 @ 100% + 2880×1800 @ 200%', 42, h - 56);
    },
  },
  {
    id: 'zero-dollar-swiss',
    label: '$0.00 Free Forever',
    photoUrl: '/cards/pm_skyscraper.png',
    bg: '#EBEBE7',
    renderOverlay: (ctx, w, h, img) => {
      ctx.fillStyle = '#EFECE6';
      ctx.fillRect(0, 0, w, h);
      ctx.fillStyle = '#141416';
      ctx.fillRect(w * 0.24, h * 0.42, w * 0.68, h * 0.48);
      if (img) {
        ctx.save();
        ctx.beginPath();
        ctx.rect(w * 0.34, h * 0.34, w * 0.56, h * 0.56);
        ctx.clip();
        drawCover(ctx, img, w * 0.34, h * 0.34, w * 0.56, h * 0.56);
        ctx.restore();
      }
      ctx.fillStyle = '#141416';
      ctx.font = '600 124px "Inter Tight", sans-serif';
      ctx.fillText('$0', 38, 148);
      ctx.font = '500 32px "Inter Tight", sans-serif';
      ctx.fillText('Local Ollama & MCP', 42, 202);
      ctx.font = '500 16px "Inter Tight", sans-serif';
      ctx.fillStyle = 'rgba(20,20,22,0.65)';
      ctx.fillText('NO $20/MO SUBSCRIPTION', 42, h - 52);
    },
  },
  {
    id: 'opal-dual-multiapp',
    label: 'Multi-App Workflows',
    photoUrl: '/opal/demo_calc.jpg',
    bg: '#121317',
    renderOverlay: (ctx, w, h, img) => {
      ctx.fillStyle = '#121317';
      ctx.fillRect(0, 0, w, h);
      if (img) {
        ctx.save();
        ctx.beginPath();
        ctx.roundRect(28, 190, w - 56, 560, 22);
        ctx.clip();
        drawCover(ctx, img, 28, 190, w - 56, 560);
        ctx.restore();
      }
      ctx.fillStyle = 'rgba(245,245,247,0.58)';
      ctx.font = '500 16px "Inter Tight", sans-serif';
      ctx.fillText('FILES · BILLS · TABLES · SPOTIFY', 40, 62);
      ctx.fillStyle = '#F5F5F7';
      ctx.font = '500 68px "Inter Tight", sans-serif';
      ctx.fillText('Hands free.', 38, 142);
    },
  },
  {
    id: 'opal-emblem-card',
    label: 'Opal Optical Mark',
    photoUrl: '/opal/opal_logo.jpg',
    bg: '#050507',
    renderOverlay: (ctx, w, h, img) => {
      ctx.fillStyle = '#050507';
      ctx.fillRect(0, 0, w, h);
      if (img) drawCover(ctx, img, 0, 0, w, h);
      ctx.fillStyle = 'rgba(245,245,247,0.75)';
      ctx.font = '500 17px "Inter Tight", sans-serif';
      ctx.fillText('MIT / APACHE-2.0', 42, 62);
      ctx.fillText('@LYMVISTA CORE', w - 196, 62);
      ctx.fillStyle = '#F5F5F7';
      ctx.font = '400 96px "Instrument Serif", Georgia, serif';
      ctx.fillText('Opal', 44, h - 54);
    },
  },
  {
    id: 'opal-147ms-monolith',
    label: '147 ms DWM Capture',
    photoUrl: '/opal/island_dual.png',
    bg: '#E8E9ED',
    renderOverlay: (ctx, w, h, img) => {
      ctx.fillStyle = '#EAEBEF';
      ctx.fillRect(0, 0, w, h);
      ctx.fillStyle = '#1D1D1F';
      ctx.font = '600 148px "Inter Tight", sans-serif';
      ctx.fillText('147', 34, 178);
      ctx.font = '500 44px "Inter Tight", sans-serif';
      ctx.fillText('milliseconds', 42, 232);

      if (img) {
        ctx.save();
        ctx.beginPath();
        ctx.roundRect(38, 300, w - 76, 220, 24);
        ctx.clip();
        drawCover(ctx, img, 38, 300, w - 76, 220);
        ctx.restore();
      }

      ctx.fillStyle = '#1D1D1F';
      ctx.font = '500 22px "Inter Tight", sans-serif';
      ctx.fillText('DWM + CF_DIB Clipboard', 42, h - 98);
      ctx.fillStyle = 'rgba(29,29,31,0.62)';
      ctx.font = '400 17px "Inter Tight", sans-serif';
      ctx.fillText('WDA_EXCLUDEFROMCAPTURE hides HUD automatically', 42, h - 64);
    },
  },
  {
    id: 'opal-mcp-architecture',
    label: 'DeskDive MCP Server',
    photoUrl: '/cards/pm_blue_sculpture.png',
    bg: '#123E6B',
    renderOverlay: (ctx, w, h, img) => {
      ctx.fillStyle = '#102C4C';
      ctx.fillRect(0, 0, w, h);
      if (img) {
        ctx.globalAlpha = 0.78;
        drawCover(ctx, img, 0, 0, w, h);
        ctx.globalAlpha = 1;
      }
      ctx.fillStyle = '#FFFFFF';
      ctx.font = '600 92px "Inter Tight", sans-serif';
      ctx.fillText('MCP', 40, 128);
      ctx.font = '500 26px "Inter Tight", sans-serif';
      ['Claude Code', 'OpenAI Codex', 'Antigravity', 'Cursor'].forEach((name, idx) => {
        ctx.fillText(`→ ${name}`, 44, h - 186 + idx * 38);
      });
    },
  },
  {
    id: 'opal-takeover-safety',
    label: '10.7 ms Human Takeover',
    photoUrl: '/cards/pm_signal_beam.png',
    bg: '#0E0E11',
    renderOverlay: (ctx, w, h, img) => {
      ctx.fillStyle = '#0E0E11';
      ctx.fillRect(0, 0, w, h);
      if (img) {
        ctx.globalAlpha = 0.42;
        drawCover(ctx, img, 0, 0, w, h);
        ctx.globalAlpha = 1;
      }
      ctx.strokeStyle = 'rgba(245,245,247,0.22)';
      for (let i = 0; i < 5; i++) {
        ctx.lineWidth = 10 - i * 1.5;
        const ix = 54 + i * 44;
        const iy = 58 + i * 54;
        ctx.strokeRect(ix, iy, w - ix * 2, h * 0.66 - iy * 1.08);
      }
      ctx.fillStyle = '#F5F5F7';
      ctx.font = '600 88px "Inter Tight", sans-serif';
      ctx.fillText('10.7 ms', 42, h - 98);
      ctx.fillStyle = 'rgba(245,245,247,0.68)';
      ctx.font = '500 19px "Inter Tight", sans-serif';
      ctx.fillText('INSTANT MOUSE TAKEOVER · XBUTTON1 TAP', 44, h - 54);
    },
  },
];

let cachedCanvases: HTMLCanvasElement[] | null = null;
let cachedDataUrls: string[] | null = null;
let loadPromise: Promise<HTMLCanvasElement[]> | null = null;

function loadImage(url: string): Promise<HTMLImageElement | null> {
  return new Promise((resolve) => {
    const img = new Image();
    img.crossOrigin = 'anonymous';
    img.onload = () => resolve(img);
    img.onerror = () => resolve(null);
    img.src = url;
  });
}

export async function buildPosterCanvases(): Promise<HTMLCanvasElement[]> {
  if (cachedCanvases) return cachedCanvases;
  if (loadPromise) return loadPromise;

  loadPromise = (async () => {
    try {
      await document.fonts.ready;
    } catch {
      /* ignore */
    }
    const imgs = await Promise.all(POSTER_SPECS.map((s) => loadImage(s.photoUrl)));
    const canvases = POSTER_SPECS.map((spec, idx) => {
      const c = document.createElement('canvas');
      c.width = 600;
      c.height = 800;
      const ctx = c.getContext('2d')!;
      spec.renderOverlay(ctx, c.width, c.height, imgs[idx]);
      return c;
    });
    cachedCanvases = canvases;
    cachedDataUrls = canvases.map((c) => c.toDataURL('image/jpeg', 0.92));
    return canvases;
  })();

  return loadPromise;
}

export async function getPosterDataUrls(): Promise<string[]> {
  if (cachedDataUrls) return cachedDataUrls;
  await buildPosterCanvases();
  return cachedDataUrls || [];
}

export async function buildThreePosterTextures(): Promise<THREE.CanvasTexture[]> {
  const canvases = await buildPosterCanvases();
  return canvases.map((c) => {
    const tex = new THREE.CanvasTexture(c);
    tex.colorSpace = THREE.SRGBColorSpace;
    tex.anisotropy = 4;
    tex.needsUpdate = true;
    return tex;
  });
}
