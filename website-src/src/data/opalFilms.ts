export type OpalAudience =
  | 'Learn Software'
  | 'Auto-Fill & Forms'
  | 'Hands for Agents'
  | 'Time-Savers'
  | '$0 & Comfort';

export interface OpalFilmItem {
  num: string;
  id: string;
  title: string;
  shortLabel: string;
  audience: OpalAudience;
  metric: string;
  timeSaved: string;
  file: string;
  summary: string;
  whyNonObvious: string;
}

export interface OpalApplicationCard {
  id: string;
  category: OpalAudience;
  title: string;
  apps: string;
  modeBadge: string;
  timeSaved: string;
  image: string;
  desc: string;
}

const RELEASE_VIDEO_BASE =
  'https://github.com/simoneggert16-png/opal/releases/download/v1.3.0';

export function resolveVideoSrc(filename: string): string {
  if (typeof window !== 'undefined' && window.location.hostname === 'localhost') {
    return `/videos/${filename}`;
  }
  return `${RELEASE_VIDEO_BASE}/${filename}`;
}

export const OPAL_FILMS: OpalFilmItem[] = [
  {
    num: '11',
    id: 'software-coach',
    title: 'Teach me unfamiliar software — or do it for me',
    shortLabel: '11 Software Coach',
    audience: 'Learn Software',
    metric: 'Teach + Co-Pilot',
    timeSaved: 'Saves ~45 min learning curve',
    file: '11_Software_Coach_And_Do.mp4',
    summary:
      'Never used a complex pro editor before? Opal highlights the exact buttons live on your screen step-by-step — or executes the entire grading, masking, and export workflow for you.',
    whyNonObvious:
      'Instead of watching 25-minute YouTube tutorials, Opal draws live Win32 callout boxes directly over your open app window.',
  },
  {
    num: '12',
    id: 'smart-autofill',
    title: '28-field forms & tax claims auto-filled',
    shortLabel: '12 Form Auto-Fill',
    audience: 'Auto-Fill & Forms',
    metric: '28 fields · 4s',
    timeSaved: 'Saves ~25 min per form',
    file: '12_Smart_Form_Autofill.mp4',
    summary:
      'Reads your local notes and PDF receipts, fills 28 required inputs, IBANs, and expense line items in 4 seconds, and pauses safely right before Submit.',
    whyNonObvious:
      'Browser autofill only knows your name and street. Opal cross-references local invoices, IDs, and multi-item tables across desktop and web portals.',
  },
  {
    num: '13',
    id: 'agent-arms',
    title: 'Physical hands & arms for coding agents',
    shortLabel: '13 Hands for Agents',
    audience: 'Hands for Agents',
    metric: 'Win32 E2E · $0',
    timeSaved: 'Autonomous UI QA loop',
    file: '13_Hands_For_AI_Agents.mp4',
    summary:
      'Claude Code, OpenAI Codex, and Antigravity compile a native Windows app, launch it, click real buttons via deskdive mcp, and visually verify every screen.',
    whyNonObvious:
      'Closes the loop beyond terminal unit tests — terminal agents can finally see and operate real Win32, WPF, and game windows.',
  },
  {
    num: '14',
    id: 'legacy-erp',
    title: 'Automate legacy software with zero APIs',
    shortLabel: '14 Legacy ERP',
    audience: 'Hands for Agents',
    metric: 'Zero API Needed',
    timeSaved: 'Saves ~38 min/day',
    file: '14_Legacy_App_Bridge.mp4',
    summary:
      'Bridges supplier PDF manifests directly into classic 2019 desktop ERP, warehouse, and accounting grids that have no REST API or Zapier integration.',
    whyNonObvious:
      'If a human can see and click it on Windows, Opal can automate it — zero IT migration required.',
  },
  {
    num: '15',
    id: 'batch-study',
    title: 'Vision batch-renaming & study flashcards',
    shortLabel: '15 Batch + Study',
    audience: 'Time-Savers',
    metric: '18 cards · 4.2s',
    timeSaved: 'Saves ~50 min exam prep',
    file: '15_Batch_Photo_And_Study_Prep.mp4',
    summary:
      'Inspects cryptic IMG_9481.jpg and SCAN_0014.pdf files visually, renames the whole folder by topic, and extracts 18 structured Markdown/Anki flashcards.',
    whyNonObvious:
      'Renames files by what is actually visible inside the photo or scan — entirely on your PC.',
  },
  {
    num: '16',
    id: 'morning-sweep',
    title: '42 minutes of morning admin in 38 seconds',
    shortLabel: '16 42m Saved',
    audience: 'Time-Savers',
    metric: '4 Apps · 38s',
    timeSaved: '42 min saved / morning',
    file: '16_Forty_Minutes_In_Forty_Seconds.mp4',
    summary:
      'Sorts Downloads, logs 4 open invoices, fills a 28-field reimbursement form, and starts deep-work focus audio across 4 Windows apps in one sweep.',
    whyNonObvious:
      'Chains multiple unrelated Windows apps into one spoken routine at $0.00 local cost.',
  },
  {
    num: '01',
    id: 'overview',
    title: 'Act across native Windows 11 apps',
    shortLabel: '01 Win11 Overview',
    audience: 'Time-Savers',
    metric: '60 FPS · 0.0 px',
    timeSaved: 'Zero tab-switching',
    file: '01_Opal_Overview.mp4',
    summary:
      'Lives in a 60 FPS Liquid Glass Dynamic Island at the top of Windows 11 and operates Paint, File Explorer, Notepad, Calculator, and Spotify directly.',
    whyNonObvious:
      'Drives every Win32, WPF, and UWP window across multi-DPI monitors with 0.0 px cursor drift.',
  },
  {
    num: '02',
    id: 'setup',
    title: '30-second popup setup (no terminal)',
    shortLabel: '02 30s Setup',
    audience: '$0 & Comfort',
    metric: '1-Click Setup',
    timeSaved: 'Live in 30 seconds',
    file: '02_Thirty_Second_Setup.mp4',
    summary:
      'Run the verified 1-line installer or Opal-Setup.exe. Pick $0.00 Free Local Mode or paste a Google AI Studio key in the native popup and click Finish.',
    whyNonObvious:
      'Designed for normal Windows users — zero config files or CLI flags required.',
  },
  {
    num: '03',
    id: 'folders',
    title: 'Messy Downloads folder cleaned live',
    shortLabel: '03 Downloads',
    audience: 'Time-Savers',
    metric: 'File Explorer',
    timeSaved: 'Saves ~20 min cleanup',
    file: '03_Folder_Cleanup.mp4',
    summary:
      'Categorizes scattered PDFs, receipts, lecture decks, photos, and ZIPs straight inside Windows File Explorer from one spoken sentence.',
    whyNonObvious:
      'Zero private files uploaded to external cloud servers.',
  },
  {
    num: '04',
    id: 'bills',
    title: 'Open invoices typed straight into sheets',
    shortLabel: '04 Bills → CSV',
    audience: 'Auto-Fill & Forms',
    metric: 'CHF 445 Verified',
    timeSaved: 'Zero copy-paste errors',
    file: '04_Bills_To_Tables.mp4',
    summary:
      'Reads line items from an open invoice window on the left, types every row into your budget table on the right, and verifies the total.',
    whyNonObvious:
      'Eliminates Alt+Tab typos across split desktop windows.',
  },
  {
    num: '05',
    id: 'zero-cost',
    title: '$0.00 forever local & MCP operating modes',
    shortLabel: '05 $0 Modes',
    audience: '$0 & Comfort',
    metric: '$0.00 / month',
    timeSaved: 'Saves $240/yr SaaS tax',
    file: '05_Zero_Dollar_Modes.mp4',
    summary:
      'Run 100% free forever via local Ollama vision models or local DeskDive MCP — or pay ~$0.003 per voice task with your own Gemini key.',
    whyNonObvious:
      'No $20/month subscription lock-in and zero telemetry.',
  },
  {
    num: '06',
    id: 'capture',
    title: '147 ms HUD-free clipboard capture',
    shortLabel: '06 147 ms Shot',
    audience: 'Time-Savers',
    metric: '147 ms CF_DIB',
    timeSaved: 'Instant Ctrl+V paste',
    file: '06_Instant_Slide_Capture.mp4',
    summary:
      'Snaps any lecture slide or window straight into your Windows CF_DIB clipboard in 147 ms while hiding its own Dynamic Island via WDA_EXCLUDEFROMCAPTURE.',
    whyNonObvious:
      'Clean, HUD-free captures ready for immediate Ctrl+V into OneNote, Word, Notion, or WhatsApp.',
  },
  {
    num: '07',
    id: 'ambient',
    title: 'Spotify SMTC, room talk & fullscreen games',
    shortLabel: '07 Audio & Games',
    audience: '$0 & Comfort',
    metric: 'Ambient Shield',
    timeSaved: '0 false triggers',
    file: '07_Music_Rooms_Gaming.mp4',
    summary:
      'Live Spotify controls in the island. Ambient Shield ignores side talk in your room, speaker gating blocks self-echo, and fullscreen games hide the HUD.',
    whyNonObvious:
      'Built for real bedrooms and offices with open speakers and gaming sessions.',
  },
  {
    num: '08',
    id: 'takeover',
    title: 'Thumb mouse tap & 10.7 ms cursor yield',
    shortLabel: '08 10.7 ms Yield',
    audience: '$0 & Comfort',
    metric: '10.74 ms Hook',
    timeSaved: 'Instant human override',
    file: '08_Thumb_Button_Takeover.mp4',
    summary:
      'Tap your rear mouse side button (XBUTTON1) to talk or interrupt mid-sentence. Move your mouse 12 px anytime and Opal yields in 10.74 ms.',
    whyNonObvious:
      'Hardware WH_MOUSE_LL hook ensures you never fight the AI for your pointer.',
  },
  {
    num: '09',
    id: 'mcp',
    title: 'Local stdio MCP server for Claude & Codex',
    shortLabel: '09 DeskDive MCP',
    audience: 'Hands for Agents',
    metric: '6 Win32 Tools',
    timeSaved: '$0 local stdio',
    file: '09_Eyes_For_Coding_Agents.mp4',
    summary:
      'Exposes desktop_observe, desktop_act, and overlay_annotate over local stdio with (generation_id, seq, scene_revision) safety fencing.',
    whyNonObvious:
      'Stale actions automatically abort if a dialog pops up mid-step.',
  },
  {
    num: '10',
    id: 'bridge',
    title: 'Zero-tab background CLI agent delegation',
    shortLabel: '10 Zero-Tab CLI',
    audience: 'Hands for Agents',
    metric: 'CREATE_NO_WINDOW',
    timeSaved: '0 terminal popups',
    file: '10_Zero_Tab_Agents.mp4',
    summary:
      'Routes voice prompts straight to installed Antigravity, Claude Code, or OpenAI Codex CLIs invisibly in the background. Built on @lymvista’s Rust DeskDive core.',
    whyNonObvious:
      'Full access to your local git repos and Obsidian vault directly from the Dynamic Island.',
  },
];

/**
 * 12 Additional Distinct Real-World Application Showcases (paired with unique screenshots wf_11..wf_24)
 * so users see the full breadth of everyday + pro + agent capabilities with ZERO repeated imagery.
 */
export const OPAL_APPLICATIONS: OpalApplicationCard[] = [
  {
    id: 'app-coach-studio',
    category: 'Learn Software',
    title: 'Live Interactive Overlay Tutor for Pro Creative Suites',
    apps: 'Photoshop · DaVinci Resolve · Darkroom · Premiere',
    modeBadge: 'Teach Me → Do It',
    timeSaved: '45 min saved',
    image: '/opal/unique/wf_11_coach_teach.jpg',
    desc: 'Ask “How do I isolate a subject and export 4K WebP?” — Opal draws numbered callout boxes right over your live UI, then offers to click every step for you.',
  },
  {
    id: 'app-blender-nodes',
    category: 'Learn Software',
    title: 'Blender 4.3 Shortcut & Geometry-Node Co-Pilot',
    apps: 'Blender · CAD · Unreal · Unity',
    modeBadge: 'Live Callouts',
    timeSaved: '3x faster 3D learning',
    image: '/opal/unique/wf_18_blender_coach.jpg',
    desc: 'Highlights buried 3D menus, modifier stacks, and shader nodes directly in your viewport so beginners never get stuck in complex 3D interfaces.',
  },
  {
    id: 'app-copilot-exec',
    category: 'Learn Software',
    title: 'One-Sentence “Do It For Me” Macro Execution',
    apps: 'Any Win32 / WPF / Web App',
    modeBadge: 'Autonomous Action',
    timeSaved: '3.1s execution',
    image: '/opal/unique/wf_12_coach_doit.jpg',
    desc: 'Once you see what Opal plans to click, say “Do it for me” — Opal adjusts sliders, toggles masks, and exports finished files automatically.',
  },
  {
    id: 'app-tax-forms',
    category: 'Auto-Fill & Forms',
    title: '28-Field Tax, Reimbursement & Permit Auto-Fill',
    apps: 'Cantonal Portals · PDF Forms · HR Portals',
    modeBadge: 'Pauses Before Submit',
    timeSaved: '25 min / form',
    image: '/opal/unique/wf_13_form_autofill.jpg',
    desc: 'Maps local profile markdown notes and PDF receipts into multi-section forms, dropdowns, and IBAN inputs, always pausing for your final click.',
  },
  {
    id: 'app-travel-checkin',
    category: 'Auto-Fill & Forms',
    title: 'Passenger Check-In, Rail Cards & Calendar Sync',
    apps: 'Browser Portals · Windows Calendar · Mail',
    modeBadge: 'Zero Payment Risk',
    timeSaved: '12 min / booking',
    image: '/opal/unique/wf_20_travel_booking.jpg',
    desc: 'Fills repetitive passenger details, loyalty cards, and billing addresses from your local vault and drops the .ics schedule into your calendar.',
  },
  {
    id: 'app-excel-pivot',
    category: 'Time-Savers',
    title: 'Instant Spreadsheet Cleaning & Pivot Table Builder',
    apps: 'Excel · LibreOffice Calc · Google Sheets',
    modeBadge: 'Formula & Chart',
    timeSaved: '25 min / sheet',
    image: '/opal/unique/wf_19_excel_pivot.jpg',
    desc: 'Turns raw 1,400-row CSV exports into grouped Pivot Tables with net-margin formulas — whether you know Excel syntax or not.',
  },
  {
    id: 'app-agent-qa',
    category: 'Hands for Agents',
    title: 'Autonomous Win32 GUI Testing for Coding Agents',
    apps: 'Claude Code · OpenAI Codex · Antigravity · Cursor',
    modeBadge: 'deskdive mcp ($0)',
    timeSaved: 'Full E2E visual loop',
    image: '/opal/unique/wf_14_agent_arms.jpg',
    desc: 'Your coding agent compiles a desktop build, observes the real HWND, clicks through checkout flows, and verifies visual state before committing.',
  },
  {
    id: 'app-legacy-erp',
    category: 'Hands for Agents',
    title: 'Legacy Enterprise ERP & Warehouse Entry Without APIs',
    apps: 'Classic Win32 ERP · SAP GUI · Local Accounting',
    modeBadge: 'No API Required',
    timeSaved: '38 min / morning',
    image: '/opal/unique/wf_15_legacy_erp.jpg',
    desc: 'Reads incoming PDF supplier manifests and enters SKUs, quantities, and batch totals directly into 15-year-old desktop grids with 0.0 px accuracy.',
  },
  {
    id: 'app-vision-rename',
    category: 'Time-Savers',
    title: 'Content-Aware Photo & Lecture Scan Renaming',
    apps: 'Windows Explorer · Obsidian · Anki',
    modeBadge: 'Local Vision',
    timeSaved: '50 min / semester',
    image: '/opal/unique/wf_16_batch_rename.jpg',
    desc: 'Renames hundreds of DSC_9481.jpg and Scan_004.pdf files based on what is actually inside each image, plus builds clean Q&A flashcards.',
  },
  {
    id: 'app-morning-routine',
    category: 'Time-Savers',
    title: 'Isolated 1920×1080 Virtual Screen & Background Sweeps',
    apps: 'Opal Virtual Screen · Win32 CreateDesktop · Playwright',
    modeBadge: 'Zero Cursor Steal',
    timeSaved: '42 min / day',
    image: '/opal/unique/wf_17_morning_routine.jpg',
    desc: 'Toggle Virtual Screen in the Dynamic Island so Opal and coding agents run background tasks at 10x speed (desktop_batch) while your mouse & monitors stay 100% free.',
  },
  {
    id: 'app-offline-vault',
    category: '$0 & Comfort',
    title: '100% Air-Gapped Local Ollama Execution ($0.00/mo)',
    apps: 'Ollama Qwen3-VL · Local Whisper',
    modeBadge: 'Zero Cloud Bytes',
    timeSaved: '$240/yr saved',
    image: '/opal/unique/wf_22_privacy_ollama.jpg',
    desc: 'Keep sensitive medical, legal, school, and financial documents 100% offline on your own GPU with zero recurring subscription fees.',
  },
  {
    id: 'app-verified-ps1',
    category: '$0 & Comfort',
    title: 'SHA-256 Verified 1-Line Windows Setup & Mixed-DPI Precision',
    apps: 'Windows 11 PowerShell · Dual-Monitor 100%+200%',
    modeBadge: '0.0 px · Verified',
    timeSaved: '5-second install',
    image: '/opal/unique/wf_24_verified_install.jpg',
    desc: 'Install cleanly via irm https://opalbridge.ch/install.ps1 | iex with cryptographic SHA-256 verification and PerMonitorV2 dual-screen accuracy.',
  },
];
