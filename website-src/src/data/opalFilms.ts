export type OpalAudience =
  | 'Whisper Flow'
  | 'Live Spotlight'
  | 'Auto-Fill & Forms'
  | 'Hands for Agents'
  | 'Virtual Screen'
  | '$0 & Security';

export type OpalArch = 'x64' | 'ARM64' | 'x86';

const RELEASE_DOWNLOAD_BASE =
  'https://github.com/simoneggert16-png/opal/releases/latest/download';

export const RELEASES_FALLBACK_URL =
  'https://github.com/simoneggert16-png/opal/releases/latest';

export function getDownloadUrls(arch: OpalArch): {
  exeUrl: string;
  zipUrl: string;
  exeName: string;
  zipName: string;
  releasesUrl: string;
} {
  const suffix = arch.toLowerCase();
  const exeName = `Opal-Setup-${suffix}.exe`;
  const zipName = `Opal-Windows-${suffix}.zip`;
  return {
    exeUrl: `${RELEASE_DOWNLOAD_BASE}/${exeName}`,
    zipUrl: `${RELEASE_DOWNLOAD_BASE}/${zipName}`,
    exeName,
    zipName,
    releasesUrl: RELEASES_FALLBACK_URL,
  };
}

export interface OpalInteractiveDemo {
  id: string;
  num: string;
  shortLabel: string;
  category: OpalAudience;
  title: string;
  apps: string;
  metric: string;
  timeSaved: string;
  spokenPrompt: string;
  promptAudio: string;
  promptDurationMs: number;
  islandActionLabel: string;
  image: string;
  hasBakedIsland?: boolean;
  summary: string;
  whyNonObvious: string;
  spotlight?: { x: number; y: number; w: number; h: number; label: string };
  steps: string[];
}

export interface OpalApplicationCard {
  id: string;
  category: OpalAudience;
  title: string;
  apps: string;
  spokenPrompt: string;
  promptAudio: string;
  modeBadge: string;
  timeSaved: string;
  image: string;
  isPortrait?: boolean;
  desc: string;
}

/**
 * 6 Flagship Film-Grade Interactive Windows 11 Demos.
 * Every single demo plays the SPOKEN USER PROMPT FIRST inside the monochrome Opal stage
 * (with ffprobe-verified Charon studio audio durations), and ONLY AFTER the spoken prompt
 * finishes does the real Windows 11 action reveal.
 */
export const OPAL_INTERACTIVE_DEMOS: OpalInteractiveDemo[] = [
  {
    id: 'whisper-flow',
    num: '01',
    shortLabel: '01 Whisper Flow',
    category: 'Whisper Flow',
    title: 'Free, local offline Wispr Flow alternative built right in',
    apps: 'Opal Flow · faster-whisper · Chrome Gmail · Slack · VS Code',
    metric: '$0 Offline · Ctrl+Shift+D',
    timeSaved: 'Saves $144/yr vs Wispr Flow',
    spokenPrompt: 'Hey Opal, dictate this follow-up email in clean English and strip out my filler words.',
    promptAudio: '/audio/prompt_whisper.mp3',
    promptDurationMs: 4710,
    islandActionLabel: 'Flow · Local Whisper (Offline · $0)',
    image: '/opal/v4/v4_03_gmail_dictation.jpg',
    hasBakedIsland: true,
    summary:
      'Press your configured mouse button or Ctrl+Shift+D in any Windows app. Opal runs local faster-whisper 100% offline, removes filler words, converts Swiss German to crisp High German or English, and types straight at your cursor.',
    whyNonObvious:
      'Zero $12/month subscription, zero audio uploaded when running offline, custom dictionary, voice snippets, and opt-in speech editing over highlighted text.',
    spotlight: { x: 29, y: 34, w: 46, h: 18, label: 'Clean email dictated at cursor · $0 offline' },
    steps: [
      'Local faster-whisper transcribed speech on-device (0 cloud bytes)',
      'Removed filler words (“äh”, “um”) and matched Email professional tone',
      'Pasted cleanly into Gmail and restored previous clipboard',
    ],
  },
  {
    id: 'live-spotlight',
    num: '02',
    shortLabel: '02 Live Spotlight',
    category: 'Live Spotlight',
    title: 'Highlights exact controls live on screen in any app — zero hallucination',
    apps: 'highlight_on_screen · Opal Spotlight Overlay · Any Windows App',
    metric: '< 2 ms Overlay · Real Tool',
    timeSaved: 'Learn any UI 3× faster',
    spokenPrompt: 'Hey Opal, show me on screen where I can post an update and highlight the exact button.',
    promptAudio: '/audio/prompt_coach.mp3',
    promptDurationMs: 4490,
    islandActionLabel: 'Opal · Live App Guide',
    image: '/opal/v4/v4_10_excel_live.jpg',
    hasBakedIsland: true,
    summary:
      'Ask “where do I click?” in a browser, Excel, Blender, or Photoshop. Opal invokes its native highlight_on_screen tool to draw a pulsing Liquid Glass spotlight frame directly over the exact control — shown here guiding live in Windows 11 Excel.',
    whyNonObvious:
      'Click-through PerMonitorV2 overlay across mixed-DPI screens — never steals focus, and if you say “just do it”, Opal clicks every step for you.',
    spotlight: { x: 40, y: 19, w: 17, h: 9, label: 'Live Spotlight · Exact Control Highlighted' },
    steps: [
      'Observed active window via DWM (147 ms · HUD excluded)',
      'Invoked highlight_on_screen(box_2d) in < 2 ms across mixed-DPI monitors',
      'Pulsing monochrome Spotlight locked onto the exact on-screen control',
    ],
  },
  {
    id: 'receipt-autofill',
    num: '03',
    shortLabel: '03 Form Auto-Fill',
    category: 'Auto-Fill & Forms',
    title: 'Reads PDF receipts & fills multi-field forms — pauses on Submit',
    apps: 'Ledger Finance · Tax Portals · HR Expense Claims',
    metric: '0.0 px Drift · Safety Gate',
    timeSaved: 'Saves 25 min / claim',
    spokenPrompt: 'Fill out this expense reimbursement from my Zurich receipt and pause right before submit.',
    promptAudio: '/audio/prompt_receipt.mp3',
    promptDurationMs: 4690,
    islandActionLabel: 'Opal · Filling expense form',
    image: '/opal/v4/v4_04_ledger_receipt.jpg',
    hasBakedIsland: true,
    summary:
      'Opal reads your local SWISS flight receipt on the left, types passenger name, route, invoice ref, and $340.00 total into Ledger Finance on the right, and stops cleanly before clicking Submit.',
    whyNonObvious:
      'Browser autofill cannot parse attached PDFs or cross-check policy caps. Opal verifies every field visually and guarantees human approval before final submission.',
    spotlight: { x: 72, y: 70, w: 10, h: 7, label: 'Paused safely before Submit' },
    steps: [
      'Parsed ZRH → LHR · #INV-4082 · $340.00 from Receipt_Flight_4082.pdf',
      'Typed all 4 reimbursement inputs via native Win32 SendInput',
      'Safety gate armed — paused cleanly before Submit Claim',
    ],
  },
  {
    id: 'excel-chart',
    num: '04',
    shortLabel: '04 Excel & Charts',
    category: 'Auto-Fill & Forms',
    title: 'Writes formulas, formats totals & inserts charts in real Excel',
    apps: 'Microsoft Excel · LibreOffice Calc · CSV Tables',
    metric: 'Locale-Safe Formulas',
    timeSaved: 'Saves 25 min / sheet',
    spokenPrompt: 'Calculate the Q4 net revenue totals in Excel and build a clean revenue chart beside the table.',
    promptAudio: '/audio/prompt_excel.mp3',
    promptDurationMs: 5520,
    islandActionLabel: 'Opal · Updating Q4_Revenue.xlsx',
    image: '/opal/v4/v4_10_excel_live.jpg',
    hasBakedIsland: true,
    summary:
      'Whether your Windows Excel is in German or English, Opal enters locale-safe formulas, bolds the Q4 Total row, and generates a clean executive bar chart directly in the worksheet.',
    whyNonObvious:
      'Zero copy-pasting tables into a web chat — Opal edits your live desktop workbook while you watch.',
    spotlight: { x: 21, y: 40, w: 28, h: 11, label: 'Q4 Total · $233,600 verified' },
    steps: [
      'Computed October–December row sums and Q4 grand total ($233,600)',
      'Selected range B4:E8 and opened Insert → Clustered Column Chart',
      'Aligned executive chart cleanly beside table with 0 formula errors',
    ],
  },
  {
    id: 'explorer-sort',
    num: '05',
    shortLabel: '05 Explorer Sort',
    category: 'Hands for Agents',
    title: 'Real Windows 11 File Explorer organization — 100% local',
    apps: 'Windows 11 File Explorer · Local Storage',
    metric: '0 Cloud Uploads',
    timeSaved: 'Saves 20 min cleanup',
    spokenPrompt: 'Clean up my messy Downloads folder and move every invoice PDF straight into Finance.',
    promptAudio: '/audio/prompt_explorer.mp3',
    promptDurationMs: 5000,
    islandActionLabel: 'Opal · Organizing Downloads',
    image: '/opal/v4/v4_05_explorer_sort.jpg',
    hasBakedIsland: true,
    summary:
      'Watches real File Explorer rows, groups design banners and routes finance invoice PDFs directly into your Invoices/ folder locally on disk — zero private files ever uploaded.',
    whyNonObvious:
      'Works directly with your real desktop folders and previews every drag-and-drop move with Opal’s compact Obsidian Cursor.',
    spotlight: { x: 24, y: 27, w: 34, h: 12, label: 'Sorted into Design Assets/ & Invoices/' },
    steps: [
      'Scanned 7 scattered files in C:\\Users\\...\\Downloads locally',
      'Moved Hero_Launch_Banner.png → Design Assets/',
      'Mapped Finance invoices → Invoices/ (Invoice_March_2026.pdf & Receipt_Flight_4082.pdf)',
    ],
  },
  {
    id: 'virtual-screen',
    num: '06',
    shortLabel: '06 Virtual Screen',
    category: 'Virtual Screen',
    title: 'Run tasks on an isolated Virtual Screen — zero cursor steal',
    apps: 'Win32 CreateDesktopW · 10× desktop_batch · Peek Live',
    metric: '1920×1080 Isolated · 10× Fast',
    timeSaved: 'Zero interruptions',
    spokenPrompt: 'Move this background task to your Virtual Screen so I can keep using my mouse and monitor.',
    promptAudio: '/audio/prompt_vscreen.mp3',
    promptDurationMs: 5050,
    islandActionLabel: 'Virtual Screen Active · Peek / Bring Here',
    image: '/opal/v4/v4_04_ledger_receipt.jpg',
    hasBakedIsland: true,
    summary:
      'Toggle Virtual Screen inside the Expanded Dynamic Island. Opal executes background workflows like Ledger expense forms at 10× batch speed on its own isolated Win32 desktop while your monitor and mouse stay 100% yours.',
    whyNonObvious:
      'Click Peek anytime for a live preview window, or click Bring Here to pull the window back onto your active screen instantaneously.',
    spotlight: { x: 39, y: 31, w: 43, h: 46, label: 'Virtual Screen · Peek · Bring Here' },
    steps: [
      'Spawned isolated OpalVirtualScreen (1920×1080) via CreateDesktopW',
      'Batched 10× faster desktop_batch actions on Ledger with zero cursor contention',
      'Live Peek & instant Bring Here controls always pinned in Dynamic Island',
    ],
  },
];

/**
 * 9 Crisp Film-Grade Real Windows 11 Workflow Blueprints (ZERO blurry wireframe images!).
 */
export const OPAL_APPLICATIONS: OpalApplicationCard[] = [
  {
    id: 'app-whisper-studio',
    category: 'Whisper Flow',
    title: 'Opal Flow Studio — Free Offline Wispr Flow Alternative',
    apps: 'Local faster-whisper · Smart AI Cleanup · Custom Dictionary',
    spokenPrompt: 'Dictate this follow-up email in clean English and strip out my filler words.',
    promptAudio: '/audio/prompt_whisper.mp3',
    modeBadge: '100% Offline · $0/mo',
    timeSaved: 'Saves $144/yr',
    image: '/opal/v4/v4_02_flow_studio.jpg',
    desc: 'Built directly into Opal. Runs faster-whisper completely offline with Smart Cleanup, Swiss German → High German, custom dictionary, voice snippets, and opt-in speech editing.',
  },
  {
    id: 'app-gmail-dictation',
    category: 'Whisper Flow',
    title: 'Instant Voice-to-Text Into Any Windows App',
    apps: 'Chrome Gmail · WhatsApp · Slack · Word · VS Code',
    spokenPrompt: 'Hey Opal, dictate this follow-up email in clean English.',
    promptAudio: '/audio/prompt_whisper.mp3',
    modeBadge: 'Any Text Field',
    timeSaved: '3× faster than typing',
    image: '/opal/v4/v4_03_gmail_dictation.jpg',
    desc: 'Tap your configured mouse button or Ctrl+Shift+D anywhere on Windows 11. Opal formats punctuation, matches your app tone, and restores your clipboard automatically.',
  },
  {
    id: 'app-universal-controls',
    category: '$0 & Security',
    title: 'Auto-Detect Any Mouse Button, Custom Hotkeys & DPAPI Vault',
    apps: 'Logitech · Razer · Corsair · SteelSeries · Windows x64 / ARM64 / x86',
    spokenPrompt: 'Click Detect Button and press any side button on any mouse — live, zero restart.',
    promptAudio: '/audio/setup_03.mp3',
    modeBadge: '23.9 MB RAM · DPAPI',
    timeSaved: 'Works with every mouse',
    image: '/opal/v4/flow_studio_controls.png',
    isPortrait: true,
    desc: 'Auto-detects any mouse button (even keys remapped by G-Hub, Options+, or Synapse), rebinds all 5 global shortcuts live, encrypts API keys with Windows DPAPI, and opens 0 network ports.',
  },
  {
    id: 'app-receipt-ledger',
    category: 'Auto-Fill & Forms',
    title: 'PDF Receipt Reading & Multi-Field Expense Auto-Fill',
    apps: 'Ledger Finance · Tax Portals · HR Reimbursements',
    spokenPrompt: 'Fill out this expense reimbursement from my Zurich receipt and pause before submit.',
    promptAudio: '/audio/prompt_receipt.mp3',
    modeBadge: 'Pauses Before Submit',
    timeSaved: '25 min / form',
    image: '/opal/v4/v4_04_ledger_receipt.jpg',
    desc: 'Reads real PDF receipts side-by-side, fills every field with 0.0 px accuracy, and stops safely at the human review gate before final submission.',
  },
  {
    id: 'app-live-spotlight',
    category: 'Live Spotlight',
    title: 'Live Screen Highlighting & Interactive Software Guide',
    apps: 'Microsoft Excel · Photoshop · Blender · Any Web App',
    spokenPrompt: 'Show me on screen where to click and highlight the exact button.',
    promptAudio: '/audio/prompt_coach.mp3',
    modeBadge: 'highlight_on_screen',
    timeSaved: '3× faster learning',
    image: '/opal/v4/v4_10_excel_live.jpg',
    desc: 'Native monochrome Spotlight Overlay highlights the exact UI control over any app in < 2 ms without stealing focus — or say “do it for me” to execute automatically.',
  },
  {
    id: 'app-explorer-sort',
    category: 'Hands for Agents',
    title: 'Local File Explorer Sorting & Invoice Organization',
    apps: 'Windows 11 File Explorer · Local SSD',
    spokenPrompt: 'Clean up my messy Downloads folder and move every invoice PDF into Finance.',
    promptAudio: '/audio/prompt_explorer.mp3',
    modeBadge: '0 Cloud Uploads',
    timeSaved: '20 min / cleanup',
    image: '/opal/v4/v4_05_explorer_sort.jpg',
    desc: 'Organizes scattered banners, receipts, and quarterly Excel budgets right inside File Explorer — routing invoice PDFs cleanly into your Invoices/ finance folder with zero cloud uploads.',
  },
  {
    id: 'app-virtual-screen',
    category: 'Virtual Screen',
    title: 'Isolated 1920×1080 Virtual Screen & Expanded Command HUD',
    apps: 'Win32 CreateDesktopW · Spotify SMTC · Peek Live · Bring Here',
    spokenPrompt: 'Move this background task to your Virtual Screen so I can keep working.',
    promptAudio: '/audio/prompt_vscreen.mp3',
    modeBadge: '0 Cursor Steal',
    timeSaved: 'Parallel multitasking',
    image: '/opal/v4/v4_04_ledger_receipt.jpg',
    desc: 'Run long workflows like Ledger forms in the background while your mouse and screen stay 100% yours. Peek Live or click Bring Here right from the Dynamic Island.',
  },
  {
    id: 'app-agent-hands',
    category: 'Hands for Agents',
    title: 'Physical Windows 11 Hands for Claude Code, Codex & Antigravity',
    apps: 'Claude Code · OpenAI Codex · Antigravity · Cursor (Local MCP)',
    spokenPrompt: 'Delegate headlessly to local coding agents with zero extra terminal windows.',
    promptAudio: '/audio/setup_04.mp3',
    modeBadge: 'deskdive mcp · $0',
    timeSaved: 'Full E2E visual loop',
    image: '/opal/v4/v4_07_expanded_hud.jpg',
    desc: 'Local Rust deskdive mcp exposes 7 scene-fenced Win32 tools over stdio so terminal coding agents can see, click, batch-execute, and verify real Windows apps.',
  },
  {
    id: 'app-native-security',
    category: '$0 & Security',
    title: 'Pure Rust + .NET 10 Native Performance (x64 · ARM64 · x86)',
    apps: '23.9 MB Working Set · Windows DPAPI · NTFS User ACLs',
    spokenPrompt: 'Download native Opal for Windows x64, ARM64, or x86 in 24 megabytes of RAM.',
    promptAudio: '/audio/setup_01.mp3',
    modeBadge: 'MIT / Apache-2.0',
    timeSaved: '91% less RAM than Electron',
    image: '/opal/v4/v4_11_native_private.jpg',
    desc: 'Zero Electron runtime, zero background telemetry, zero open ports, DPAPI-encrypted secrets, and full multi-architecture compatibility across every Windows PC.',
  },
];
