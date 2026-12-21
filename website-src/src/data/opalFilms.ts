export interface OpalFilmItem {
  num: string;
  id: string;
  title: string;
  shortLabel: string;
  audience: 'Everyday' | 'Builders' | '$0 & Open';
  metric: string;
  file: string;
  summary: string;
  whyNonObvious: string;
}

export const OPAL_FILMS: OpalFilmItem[] = [
  {
    num: '01',
    id: 'overview',
    title: 'Act across Windows 11',
    shortLabel: '01 Overview',
    audience: 'Everyday',
    metric: '60 FPS · 0.0 px',
    file: '/videos/01_Opal_Overview.mp4',
    summary:
      'Lives in a 60 FPS Liquid Glass Dynamic Island at the top of Windows 11 and operates real native apps — Paint, File Explorer, Notepad, Calculator, and Spotify.',
    whyNonObvious:
      'Browser extensions stop at the browser tab. Opal drives every Win32, WPF, and UWP window across multi-DPI monitors with 0.0 px cursor drift.',
  },
  {
    num: '02',
    id: 'setup',
    title: '30-second popup setup',
    shortLabel: '02 30s Setup',
    audience: 'Everyday',
    metric: '1-Click .exe',
    file: '/videos/02_Thirty_Second_Setup.mp4',
    summary:
      'Run Opal-Setup.exe once. A native popup opens where you pick $0.00 Free Local Mode or paste a Google AI Studio key and click Finish.',
    whyNonObvious:
      'Zero config files, zero PowerShell commands, and zero environment variables required for everyday users.',
  },
  {
    num: '03',
    id: 'folders',
    title: '200 Downloads sorted live',
    shortLabel: '03 Downloads',
    audience: 'Everyday',
    metric: 'File Explorer',
    file: '/videos/03_Folder_Cleanup.mp4',
    summary:
      'Watch real Windows 11 File Explorer sort scattered PDFs, screenshots, invoices, and ZIPs into clean folders from a single spoken sentence.',
    whyNonObvious:
      'Operates directly on your local filesystem and Explorer windows without uploading private files to third-party SaaS servers.',
  },
  {
    num: '04',
    id: 'bills',
    title: 'Invoices typed into sheets',
    shortLabel: '04 Bills → Sheet',
    audience: 'Everyday',
    metric: 'Dual-Window',
    file: '/videos/04_Bills_To_Tables.mp4',
    summary:
      'Reads line items from an open invoice window on the left, types every row into your budget table on the right, and verifies the sum in Calculator.',
    whyNonObvious:
      'Bridges legacy desktop PDFs, spreadsheets, and accounting tools that expose zero API or cloud webhook.',
  },
  {
    num: '05',
    id: 'zero-cost',
    title: '$0.00 forever operating modes',
    shortLabel: '05 $0 Modes',
    audience: '$0 & Open',
    metric: '$0.00 / mo',
    file: '/videos/05_Zero_Dollar_Modes.mp4',
    summary:
      'Run 100% free forever via local Ollama vision models or local DeskDive MCP — or pay ~$0.003 per voice task with your own Gemini key.',
    whyNonObvious:
      'No $20/month SaaS lock-in. Heavy daily voice usage stays well under $3–$5/month, and local/MCP modes cost $0.00.',
  },
  {
    num: '06',
    id: 'capture',
    title: '147 ms invisible capture',
    shortLabel: '06 147 ms Shot',
    audience: 'Everyday',
    metric: '147 ms DWM',
    file: '/videos/06_Instant_Slide_Capture.mp4',
    summary:
      'Captures any lecture slide or window straight into your Windows CF_DIB clipboard in 147 ms while excluding its own island via WDA_EXCLUDEFROMCAPTURE.',
    whyNonObvious:
      'Ready for instant Ctrl+V into Word, OneNote, Notion, or WhatsApp without HUD clutter in the screenshot.',
  },
  {
    num: '07',
    id: 'ambient',
    title: 'Spotify, room talk & games',
    shortLabel: '07 Audio & Games',
    audience: 'Everyday',
    metric: 'Ambient Shield',
    file: '/videos/07_Music_Rooms_Gaming.mp4',
    summary:
      'Live Windows SMTC Spotify controls in the island. Ambient Shield ignores side talk in your room, speaker gating blocks self-echo, and fullscreen games hide the HUD.',
    whyNonObvious:
      'Works on open desktop speakers without triggering itself and never overlaps fullscreen DirectX/Vulkan games or movies.',
  },
  {
    num: '08',
    id: 'takeover',
    title: 'Thumb tap & 10.7 ms takeover',
    shortLabel: '08 10.7 ms Safety',
    audience: 'Everyday',
    metric: '10.74 ms',
    file: '/videos/08_Thumb_Button_Takeover.mp4',
    summary:
      'Tap your rear mouse side button (XBUTTON1) to speak or interrupt mid-sentence. Move your mouse 12 px anytime and Opal yields in 10.74 ms.',
    whyNonObvious:
      'Low-level WH_MOUSE_LL hardware hook guarantees you never fight the assistant for your cursor.',
  },
  {
    num: '09',
    id: 'mcp',
    title: 'Eyes & hands for coding agents',
    shortLabel: '09 Agent MCP',
    audience: 'Builders',
    metric: 'Local MCP $0',
    file: '/videos/09_Eyes_For_Coding_Agents.mp4',
    summary:
      'Run deskdive mcp locally at $0. Claude Code, OpenAI Codex, Cursor, and Antigravity observe live desktop builds, draw annotations, and click real UI.',
    whyNonObvious:
      'Gives terminal-bound coding agents genuine Win32 GUI vision and scene-fenced input verification.',
  },
  {
    num: '10',
    id: 'bridge',
    title: 'Zero-tab agent bridge & credits',
    shortLabel: '10 Zero-Tab CLI',
    audience: 'Builders',
    metric: 'CREATE_NO_WINDOW',
    file: '/videos/10_Zero_Tab_Agents.mp4',
    summary:
      'Delegates voice requests headlessly to Antigravity, Claude Code, or OpenAI Codex with zero terminal popups. Built in .NET 10 on @lymvista’s Rust DeskDive core.',
    whyNonObvious:
      'Combines instant desktop voice UX with deep local codebase & vault intelligence — 100% open source under MIT / Apache-2.0.',
  },
];
