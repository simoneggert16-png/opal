import * as THREE from 'three';

export interface PosterSpec {
  id: string;
  label: string;
  photoUrl: string;
  bg: string;
  eyebrow: string;
  headline: string;
  footer: string;
  light: boolean;
}

function drawCover(
  ctx: CanvasRenderingContext2D,
  img: HTMLImageElement,
  x: number,
  y: number,
  w: number,
  h: number
) {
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
 * Unified Pure Black & White + Subtle Sky-Blue (#38BDF8) Editorial 600x800 Cards
 * powered exclusively by real V4 1080p Windows 11 & Opal WPF renders (zero blurry wireframes!).
 */
export const POSTER_SPECS: PosterSpec[] = [
  {
    id: 'c01-liquid-glass',
    label: 'Opal Liquid Glass',
    photoUrl: '/opal/v4/v4_01_hero.jpg',
    bg: '#090A0F',
    eyebrow: 'OPAL 2.0 · WINDOWS 11',
    headline: 'Opal 2.0',
    footer: 'PURE RUST + .NET 10 · 23.9 MB RAM',
    light: false,
  },
  {
    id: 'c02-whisper-studio',
    label: 'Opal Flow Studio',
    photoUrl: '/opal/v4/v4_02_flow_studio.jpg',
    bg: '#F5F5F7',
    eyebrow: 'FREE WISPR FLOW ALTERNATIVE',
    headline: 'Whisper.',
    footer: '100% OFFLINE FASTER-WHISPER · $0/MO',
    light: true,
  },
  {
    id: 'c03-gmail-dictation',
    label: 'Speak Into Any App',
    photoUrl: '/opal/v4/v4_03_gmail_dictation.jpg',
    bg: '#0B0C11',
    eyebrow: 'SMART CLEANUP · SWISS DE -> EN',
    headline: 'Dictate.',
    footer: 'CHROME · SLACK · WORD · VS CODE',
    light: false,
  },
  {
    id: 'c04-ledger-receipt',
    label: 'Receipt Auto-Fill',
    photoUrl: '/opal/v4/v4_04_ledger_receipt.jpg',
    bg: '#FFFFFF',
    eyebrow: 'RECEIPTS -> EXPENSE FORMS',
    headline: 'Auto-Fill.',
    footer: 'PAUSES SAFELY BEFORE SUBMIT',
    light: true,
  },
  {
    id: 'c05-explorer-sort',
    label: 'File Explorer Sort',
    photoUrl: '/opal/v4/v4_05_explorer_sort.jpg',
    bg: '#0B0C11',
    eyebrow: 'REAL WINDOWS 11 EXPLORER',
    headline: 'Sorted.',
    footer: 'LOCAL DISK ONLY · 0 CLOUD BYTES',
    light: false,
  },
  {
    id: 'c06-excel-guide',
    label: 'Live Spotlight & Excel',
    photoUrl: '/opal/v4/v4_10_excel_live.jpg',
    bg: '#F5F5F7',
    eyebrow: 'HIGHLIGHT_ON_SCREEN · < 2 MS',
    headline: 'Spotlight.',
    footer: 'SHOWS EXACT BUTTONS OR CLICKS FOR YOU',
    light: true,
  },
  {
    id: 'c07-virtual-screen',
    label: 'Virtual Screen HUD',
    photoUrl: '/opal/v4/v4_04_ledger_receipt.jpg',
    bg: '#090A0F',
    eyebrow: 'ISOLATED 1920×1080 DESKTOP',
    headline: 'VScreen.',
    footer: 'PEEK LIVE · BRING HERE · 0 CURSOR STEAL',
    light: false,
  },
  {
    id: 'c08-controls-security',
    label: 'Any Mouse & DPAPI Security',
    photoUrl: '/opal/v4/flow_studio_controls.png',
    bg: '#FFFFFF',
    eyebrow: 'ALL MICE · HOTKEYS · DPAPI VAULT',
    headline: 'Controls.',
    footer: 'NATIVE X64 · ARM64 · X86 · 0 OPEN PORTS',
    light: true,
  },
  {
    id: 'c09-agent-hands',
    label: 'Coding Agent Hands',
    photoUrl: '/opal/v4/v4_07_expanded_hud.jpg',
    bg: '#090A0F',
    eyebrow: 'CLAUDE CODE · CODEX · ANTIGRAVITY',
    headline: 'MCP Arms.',
    footer: 'LOCAL STDIO DESKDIVE CORE (@LYMVISTA)',
    light: false,
  },
  {
    id: 'c10-native-private',
    label: 'Native & Private',
    photoUrl: '/opal/v4/v4_11_native_private.jpg',
    bg: '#F5F5F7',
    eyebrow: 'ZERO ELECTRON · ZERO SUBSCRIPTION',
    headline: '23.9 MB.',
    footer: 'MIT OR APACHE-2.0 · OPALBRIDGE.CH',
    light: true,
  },
  {
    id: 'c11-flow-general',
    label: 'Flow Settings',
    photoUrl: '/opal/v4/flow_studio_general.png',
    bg: '#0B0C11',
    eyebrow: 'DICTIONARY · SNIPPETS · VOICE EDIT',
    headline: 'Flow UI.',
    footer: 'CONFIGURABLE TONE PER WINDOWS APP',
    light: false,
  },
  {
    id: 'c12-endcard',
    label: 'Just Say It',
    photoUrl: '/opal/v4/v4_08_endcard.jpg',
    bg: '#090A0F',
    eyebrow: '10.7 MS PHYSICAL MOUSE YIELD',
    headline: 'Just say it.',
    footer: 'DOWNLOAD FREE · OPALBRIDGE.CH',
    light: false,
  },
];

function renderCardSpec(
  ctx: CanvasRenderingContext2D,
  w: number,
  h: number,
  spec: PosterSpec,
  img: HTMLImageElement | null,
  idx: number
) {
  ctx.fillStyle = spec.bg;
  ctx.fillRect(0, 0, w, h);

  const ink = spec.light ? '#141416' : '#F5F5F7';
  const muted = spec.light ? 'rgba(20,20,22,0.56)' : 'rgba(245,245,247,0.58)';
  const hairline = spec.light ? 'rgba(20,20,22,0.10)' : 'rgba(255,255,255,0.12)';

  const layoutVariant = idx % 3;

  if (layoutVariant === 0) {
    ctx.fillStyle = muted;
    ctx.font = '500 14px "Inter Tight", sans-serif';
    ctx.fillText(spec.eyebrow, 36, 50);

    ctx.fillStyle = ink;
    ctx.font = '600 78px "Inter Tight", sans-serif';
    ctx.fillText(spec.headline, 34, 130);

    if (img) {
      ctx.save();
      ctx.beginPath();
      ctx.roundRect(30, 162, w - 60, 546, 20);
      ctx.clip();
      drawCover(ctx, img, 30, 162, w - 60, 546);
      ctx.restore();
      ctx.strokeStyle = hairline;
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.roundRect(30, 162, w - 60, 546, 20);
      ctx.stroke();
    }

    ctx.fillStyle = muted;
    ctx.font = '500 14px "Inter Tight", sans-serif';
    ctx.fillText(spec.footer, 36, h - 40);
  } else if (layoutVariant === 1) {
    if (img) {
      ctx.save();
      ctx.beginPath();
      ctx.roundRect(28, 28, w - 56, 534, 20);
      ctx.clip();
      drawCover(ctx, img, 28, 28, w - 56, 534);
      ctx.restore();
      ctx.strokeStyle = hairline;
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.roundRect(28, 28, w - 56, 534, 20);
      ctx.stroke();
    }

    // Subtle single sky-blue accent dot
    ctx.fillStyle = '#38BDF8';
    ctx.beginPath();
    ctx.arc(42, 601, 4.5, 0, Math.PI * 2);
    ctx.fill();

    ctx.fillStyle = muted;
    ctx.font = '500 14px "Inter Tight", sans-serif';
    ctx.fillText(spec.eyebrow, 56, 606);

    ctx.fillStyle = ink;
    ctx.font = '600 78px "Inter Tight", sans-serif';
    ctx.fillText(spec.headline, 34, 690);

    ctx.fillStyle = muted;
    ctx.font = '500 14px "Inter Tight", sans-serif';
    ctx.fillText(spec.footer, 36, h - 42);
  } else {
    ctx.strokeStyle = hairline;
    ctx.lineWidth = 1.5;
    ctx.beginPath();
    ctx.moveTo(0, 146);
    ctx.lineTo(w, 146);
    ctx.moveTo(w - 106, 0);
    ctx.lineTo(w - 106, 146);
    ctx.stroke();

    ctx.fillStyle = muted;
    ctx.font = '500 14px "Inter Tight", sans-serif';
    ctx.fillText(spec.eyebrow, 36, 46);
    ctx.fillText(String(idx + 1).padStart(2, '0'), w - 70, 88);

    ctx.fillStyle = ink;
    ctx.font = '500 72px "Inter Tight", sans-serif';
    ctx.fillText(spec.headline, 34, 120);

    if (img) {
      ctx.save();
      ctx.beginPath();
      ctx.roundRect(32, 176, w - 64, 528, 20);
      ctx.clip();
      drawCover(ctx, img, 32, 176, w - 64, 528);
      ctx.restore();
    }

    ctx.fillStyle = muted;
    ctx.font = '500 14px "Inter Tight", sans-serif';
    ctx.fillText(spec.footer, 36, h - 42);
  }
}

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
      renderCardSpec(ctx, c.width, c.height, spec, imgs[idx], idx);
      return c;
    });
    cachedCanvases = canvases;
    cachedDataUrls = canvases.map((c) => c.toDataURL('image/jpeg', 0.9));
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
