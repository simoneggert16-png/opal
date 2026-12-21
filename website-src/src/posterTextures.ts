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
 * 24 COMPLETELY UNIQUE Swiss-Apple Editorial 600x800 Cards — ZERO repeated images!
 * Every single card uses a distinct real Opal product or Windows 11 workflow capture.
 */
export const POSTER_SPECS: PosterSpec[] = [
  {
    id: 'c01-capsule-iris',
    label: 'Capsule Iris Mark',
    photoUrl: '/opal/opal_logo.jpg',
    bg: '#060608',
    eyebrow: 'OPAL BRIDGE · WINDOWS 11',
    headline: 'Opal 1.3',
    footer: '60 FPS LIQUID GLASS DYNAMIC ISLAND',
    light: false,
  },
  {
    id: 'c02-diamond-prism',
    label: 'Faceted Optical Core',
    photoUrl: '/opal/opal_diamond_lens.jpg',
    bg: '#090A0D',
    eyebrow: 'PURE RUST 1.89 · .NET 10',
    headline: '17 MB',
    footer: 'ZERO ELECTRON · @LYMVISTA CORE',
    light: false,
  },
  {
    id: 'c03-coach-teach',
    label: 'Software Coach',
    photoUrl: '/opal/unique/wf_11_coach_teach.jpg',
    bg: '#ECEAE4',
    eyebrow: 'LEARN ANY UNFAMILIAR APP',
    headline: 'Teach me.',
    footer: 'LIVE SCREEN CALLOUTS · OVERLAY_ANNOTATE',
    light: true,
  },
  {
    id: 'c04-coach-doit',
    label: 'Co-Pilot Execution',
    photoUrl: '/opal/unique/wf_12_coach_doit.jpg',
    bg: '#111216',
    eyebrow: 'ONE SPOKEN SENTENCE',
    headline: 'Or do it.',
    footer: 'GRADES, MASKS & EXPORTS IN 3.1 SECONDS',
    light: false,
  },
  {
    id: 'c05-form-autofill',
    label: '28-Field Form Auto-Fill',
    photoUrl: '/opal/unique/wf_13_form_autofill.jpg',
    bg: '#EFECE6',
    eyebrow: 'TAX · PERMITS · REIMBURSEMENTS',
    headline: '28 fields.',
    footer: 'FILLED FROM LOCAL NOTES · PAUSES ON SUBMIT',
    light: true,
  },
  {
    id: 'c06-agent-arms',
    label: 'Hands for AI Agents',
    photoUrl: '/opal/unique/wf_14_agent_arms.jpg',
    bg: '#0C1624',
    eyebrow: 'CLAUDE CODE · CODEX · ANTIGRAVITY',
    headline: 'AI Hands',
    footer: 'LOCAL STDIO MCP · $0.00 / MONTH',
    light: false,
  },
  {
    id: 'c07-legacy-erp',
    label: 'Legacy ERP Bridge',
    photoUrl: '/opal/unique/wf_15_legacy_erp.jpg',
    bg: '#E8EAEF',
    eyebrow: 'WIN32 WAREHOUSE & ACCOUNTING',
    headline: 'Zero API.',
    footer: 'AUTOMATES 15-YEAR-OLD DESKTOP GRIDS',
    light: true,
  },
  {
    id: 'c08-batch-rename',
    label: 'Vision Batch Rename',
    photoUrl: '/opal/unique/wf_16_batch_rename.jpg',
    bg: '#121318',
    eyebrow: 'IMG_9481 -> SEMANTIC TOPIC',
    headline: '18 cards.',
    footer: 'RENAMES SCANS & EXTRACTS FLASHCARDS',
    light: false,
  },
  {
    id: 'c09-morning-sweep',
    label: '42m Morning Sweep',
    photoUrl: '/opal/unique/wf_17_morning_routine.jpg',
    bg: '#EAE7E0',
    eyebrow: '4 WINDOWS APPS IN 38 SECONDS',
    headline: '42m saved',
    footer: 'DOWNLOADS · BILLS · FORMS · SPOTIFY',
    light: true,
  },
  {
    id: 'c10-blender-coach',
    label: 'Blender 3D Tutor',
    photoUrl: '/opal/unique/wf_18_blender_coach.jpg',
    bg: '#101217',
    eyebrow: '3D & CAD SHORTCUT GUIDE',
    headline: 'Blender.',
    footer: 'GEOMETRY NODES & SHADER CO-PILOT',
    light: false,
  },
  {
    id: 'c11-excel-pivot',
    label: 'Excel Pivot Builder',
    photoUrl: '/opal/unique/wf_19_excel_pivot.jpg',
    bg: '#EBECE8',
    eyebrow: '1,420 ROWS -> PIVOT & MARGIN',
    headline: 'Sheets.',
    footer: 'ZERO FORMULA DEBUGGING REQUIRED',
    light: true,
  },
  {
    id: 'c12-travel-fill',
    label: 'Travel & Check-In Fill',
    photoUrl: '/opal/unique/wf_20_travel_booking.jpg',
    bg: '#14161D',
    eyebrow: 'PASSENGER · RAIL CARD · CALENDAR',
    headline: 'Check-in.',
    footer: 'AUTO-FILLS PORTALS · ZERO PAYMENT RISK',
    light: false,
  },
  {
    id: 'c13-dual-dpi',
    label: '0.0 px Mixed-DPI',
    photoUrl: '/opal/unique/wf_21_dual_dpi_monitors.jpg',
    bg: '#EAEBEF',
    eyebrow: '3440×1440 (100%) + 2880×1800 (200%)',
    headline: '0.0 px',
    footer: 'PERMONITORV2 VIRTUAL DESKTOP PRECISION',
    light: true,
  },
  {
    id: 'c14-offline-ollama',
    label: '$0 Offline Ollama',
    photoUrl: '/opal/unique/wf_22_privacy_ollama.jpg',
    bg: '#0E1014',
    eyebrow: 'QWEN3-VL + LOCAL WHISPER',
    headline: '$0.00',
    footer: '100% OFFLINE ON YOUR OWN GPU',
    light: false,
  },
  {
    id: 'c15-ambient-shield',
    label: 'Ambient Room Shield',
    photoUrl: '/opal/unique/wf_23_ambient_shield.jpg',
    bg: '#ECEAE5',
    eyebrow: '24 KHZ DUPLEX · ANTI-ECHO',
    headline: 'Quiet.',
    footer: 'IGNORES ROOMMATE SIDE CONVERSATIONS',
    light: true,
  },
  {
    id: 'c16-verified-ps1',
    label: 'Verified SHA-256 Setup',
    photoUrl: '/opal/unique/wf_24_verified_install.jpg',
    bg: '#0D0E12',
    eyebrow: 'OPALBRIDGE.CH/INSTALL.PS1',
    headline: 'Verified.',
    footer: 'CRYPTOGRAPHIC SHA-256 · ZERO SMARTSCREEN BLOCK',
    light: false,
  },
  {
    id: 'c17-expanded-deck',
    label: 'Expanded Command Deck',
    photoUrl: '/opal/island_expanded.png',
    bg: '#101115',
    eyebrow: 'SPRING K=310, C=28 · 60 HZ',
    headline: 'SMTC Live',
    footer: 'SPOTIFY TRANSPORT + HEADLESS CLI PROGRESS',
    light: false,
  },
  {
    id: 'c18-dual-split',
    label: 'Dual-Island Split',
    photoUrl: '/opal/island_dual.png',
    bg: '#E7E8EC',
    eyebrow: '147 MS CF_DIB CLIPBOARD',
    headline: '147 ms',
    footer: 'WDA_EXCLUDEFROMCAPTURE HIDES HUD',
    light: true,
  },
  {
    id: 'c19-setup-free',
    label: '30-Second Free Mode',
    photoUrl: '/opal/setup_free.png',
    bg: '#EFECE6',
    eyebrow: 'NO TERMINAL · NO CONFIG FILE',
    headline: '30s Popup',
    footer: '1-CLICK $0.00 FREE LOCAL MODE',
    light: true,
  },
  {
    id: 'c20-setup-voice',
    label: 'Gemini 4 Live BYOK',
    photoUrl: '/opal/setup_voice.png',
    bg: '#131419',
    eyebrow: 'FREE AI STUDIO TIER OR BYOK',
    headline: '~$0.003',
    footer: 'NO $20/MONTH SUBSCRIPTION TAX',
    light: false,
  },
  {
    id: 'c21-live-paint',
    label: 'Multi-Stroke Vector Input',
    photoUrl: '/opal/demo_paint.jpg',
    bg: '#0A0B0E',
    eyebrow: 'SINGLE-CALL SENDINPUT BATCHING',
    headline: 'Native.',
    footer: 'DETACHED SHELLEXECUTEW (< 15 MS)',
    light: false,
  },
  {
    id: 'c22-live-calc',
    label: 'Multi-Window Synthesis',
    photoUrl: '/opal/demo_calc.jpg',
    bg: '#EAE8E2',
    eyebrow: 'NOTEPAD + PAINT + CALCULATOR',
    headline: 'Chained.',
    footer: 'CLOSING OPAL NEVER CLOSES YOUR APPS',
    light: true,
  },
  {
    id: 'c23-takeover-hook',
    label: '10.74 ms Hardware Yield',
    photoUrl: '/videos/poster_08.jpg',
    bg: '#0F1014',
    eyebrow: 'WH_MOUSE_LL HARDWARE HOOK',
    headline: '10.7 ms',
    footer: 'NUDGE MOUSE 12 PX TO RECLAIM CURSOR',
    light: false,
  },
  {
    id: 'c24-explorer-sort',
    label: 'Downloads Organizer',
    photoUrl: '/videos/poster_03.jpg',
    bg: '#E8E9ED',
    eyebrow: 'LOCAL FILESYSTEM · 0 CLOUD BYTES',
    headline: 'Sorted.',
    footer: 'BILLS · STUDY SLIDES · PHOTOS · ARCHIVES',
    light: true,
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
  const muted = spec.light ? 'rgba(20,20,22,0.58)' : 'rgba(245,245,247,0.60)';
  const hairline = spec.light ? 'rgba(20,20,22,0.12)' : 'rgba(255,255,255,0.12)';

  // Vary editorial grid layout across 3 Swiss compositions so cards feel bespoke
  const layoutVariant = idx % 3;

  if (layoutVariant === 0) {
    // Variant 0: Top monumental headline + large framed inset window
    ctx.fillStyle = muted;
    ctx.font = '500 15px "Inter Tight", sans-serif';
    ctx.fillText(spec.eyebrow, 38, 52);

    ctx.fillStyle = ink;
    ctx.font = '600 84px "Inter Tight", sans-serif';
    ctx.fillText(spec.headline, 36, 136);

    if (img) {
      ctx.save();
      ctx.beginPath();
      ctx.roundRect(32, 168, w - 64, 540, 22);
      ctx.clip();
      drawCover(ctx, img, 32, 168, w - 64, 540);
      ctx.restore();
      ctx.strokeStyle = hairline;
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.roundRect(32, 168, w - 64, 540, 22);
      ctx.stroke();
    }

    ctx.fillStyle = muted;
    ctx.font = '500 15px "Inter Tight", sans-serif';
    ctx.fillText(spec.footer, 38, h - 42);
  } else if (layoutVariant === 1) {
    // Variant 1: Top bleed visual window + bottom architectural Swiss colophon
    if (img) {
      ctx.save();
      ctx.beginPath();
      ctx.roundRect(28, 28, w - 56, 535, 22);
      ctx.clip();
      drawCover(ctx, img, 28, 28, w - 56, 535);
      ctx.restore();
      ctx.strokeStyle = hairline;
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.roundRect(28, 28, w - 56, 535, 22);
      ctx.stroke();
    }

    ctx.fillStyle = muted;
    ctx.font = '500 15px "Inter Tight", sans-serif';
    ctx.fillText(spec.eyebrow, 38, 606);

    ctx.fillStyle = ink;
    ctx.font = '600 82px "Inter Tight", sans-serif';
    ctx.fillText(spec.headline, 36, 692);

    ctx.fillStyle = muted;
    ctx.font = '500 15px "Inter Tight", sans-serif';
    ctx.fillText(spec.footer, 38, h - 44);
  } else {
    // Variant 2: Swiss grid lines + asymmetric editorial frame
    ctx.strokeStyle = hairline;
    ctx.lineWidth = 1.5;
    ctx.beginPath();
    ctx.moveTo(0, 148);
    ctx.lineTo(w, 148);
    ctx.moveTo(w - 110, 0);
    ctx.lineTo(w - 110, 148);
    ctx.stroke();

    ctx.fillStyle = muted;
    ctx.font = '500 14px "Inter Tight", sans-serif';
    ctx.fillText(spec.eyebrow, 36, 46);
    ctx.fillText(String(idx + 1).padStart(2, '0'), w - 74, 88);

    ctx.fillStyle = ink;
    ctx.font = '500 74px "Inter Tight", sans-serif';
    ctx.fillText(spec.headline, 36, 122);

    if (img) {
      ctx.save();
      ctx.beginPath();
      ctx.roundRect(34, 178, w - 68, 526, 20);
      ctx.clip();
      drawCover(ctx, img, 34, 178, w - 68, 526);
      ctx.restore();
    }

    ctx.fillStyle = muted;
    ctx.font = '500 15px "Inter Tight", sans-serif';
    ctx.fillText(spec.footer, 36, h - 44);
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
