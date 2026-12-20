/* Opal Website Interactive Controllers:
   - Fail-safe entrance release (.appear -> .is-in)
   - Mobile accessible burger menu (Esc / resize / link close)
   - Clipboard copy buttons
   - Interactive 6-State Opal Dynamic Island Simulator
   - 10-Episode Video Reel Player & Cost Calculator */
(() => {
  // 1. Fail-safe entrance animation release
  const appears = document.querySelectorAll('.appear');
  appears.forEach(el => {
    el.addEventListener('animationend', () => el.classList.add('is-in'), { once: true });
  });
  requestAnimationFrame(() => requestAnimationFrame(() => {
    appears.forEach(el => {
      if (!el.getAnimations || el.getAnimations().length === 0) el.classList.add('is-in');
    });
  }));

  // 2. Mobile menu toggle
  const burger = document.getElementById('burgerBtn');
  if (burger) {
    const closeMenu = () => {
      document.body.classList.remove('menu-open');
      burger.setAttribute('aria-expanded', 'false');
    };
    burger.addEventListener('click', () => {
      const open = document.body.classList.toggle('menu-open');
      burger.setAttribute('aria-expanded', open ? 'true' : 'false');
    });
    document.querySelectorAll('.nav-link').forEach(a => a.addEventListener('click', closeMenu));
    window.addEventListener('keydown', e => { if (e.key === 'Escape') closeMenu(); });
    window.addEventListener('resize', () => { if (window.innerWidth > 860) closeMenu(); });
  }

  // 3. Copy buttons
  document.querySelectorAll('[data-copy]').forEach(btn => {
    btn.addEventListener('click', async () => {
      const text = btn.getAttribute('data-copy');
      try {
        await navigator.clipboard.writeText(text);
        const prev = btn.textContent;
        btn.textContent = 'Copied';
        setTimeout(() => { btn.textContent = prev; }, 1600);
      } catch (_) {}
    });
  });

  // 4. Interactive Opal Dynamic Island State Simulator (Home page)
  const simCapsule = document.getElementById('simCapsule');
  const simPod = document.getElementById('simPod');
  const simNote = document.getElementById('simCaption');
  if (simCapsule) {
    const STATES = {
      idle: {
        w: '176px', h: '40px', r: '20px', pod: false,
        note: 'Idle state: 172×38 px smoked-obsidian capsule with WS_EX_NOACTIVATE (never steals focus from active Windows apps).',
        html: `<div style="display:flex;align-items:center;justify-content:space-between;height:100%;padding:0 16px;font-size:13px;font-weight:500;">
          <span style="display:inline-flex;align-items:center;gap:8px;"><span style="width:7px;height:7px;border-radius:50%;background:#30D158;"></span>Opal <span style="color:#86868B;font-variant-numeric:tabular-nums;">22:30</span></span>
          <span style="color:#A1A1A6;font-size:12px;">Mic</span>
        </div>`
      },
      media: {
        w: '296px', h: '40px', r: '20px', pod: false,
        note: 'Windows SMTC Media: reads live Spotify / browser playback metadata and album accent color with animated equalizer bars.',
        html: `<div style="display:flex;align-items:center;justify-content:space-between;height:100%;padding:0 14px;font-size:13px;">
          <span style="display:inline-flex;align-items:center;gap:10px;">
            <span style="width:22px;height:22px;border-radius:6px;background:radial-gradient(circle at 70% 30%,#86DCFF,#B83254 70%,#161A34);display:inline-block;"></span>
            <span style="font-weight:500;">Starboy</span>
            <span style="color:#86868B;font-size:12px;">The Weeknd</span>
          </span>
          <span style="color:#78D2FF;font-family:var(--font-mono);font-size:11px;letter-spacing:1px;">|||·</span>
        </div>`
      },
      split: {
        w: '324px', h: '40px', r: '20px', pod: true,
        note: 'Apple Dual-Island Split: tracks live Antigravity step progress (3/5) in the main capsule while splitting Spotify into an optical-glass satellite pod.',
        html: `<div style="display:flex;align-items:center;justify-content:space-between;height:100%;padding:0 14px;font-size:13px;">
          <span style="display:inline-flex;align-items:center;gap:9px;">
            <span style="width:15px;height:15px;border-radius:50%;border:2px solid #FFF;border-right-color:rgba(255,255,255,0.2);display:inline-block;"></span>
            <span style="font-weight:500;">Headless Agent · Obsidian + Git</span>
          </span>
          <span style="color:#A1A1A6;font-variant-numeric:tabular-nums;font-size:12.5px;">3/5</span>
        </div>`
      },
      bridge: {
        w: '338px', h: '40px', r: '20px', pod: true,
        note: 'Zero-Tab CLI Bridge: pipes spoken prompts into Antigravity, Claude Code, OpenAI Codex, or Gemini CLI via Win32 CREATE_NO_WINDOW.',
        html: `<div style="display:flex;align-items:center;justify-content:space-between;height:100%;padding:0 14px;font-size:13px;">
          <span style="display:inline-flex;align-items:center;gap:9px;">
            <span style="font-family:var(--font-mono);font-size:11px;color:#FFF;">||||</span>
            <span style="font-weight:500;">Agent · Querying Obsidian &amp; Git</span>
          </span>
          <span style="width:22px;height:22px;border-radius:50%;background:#FF453A;display:inline-flex;align-items:center;justify-content:center;"><span style="width:7px;height:7px;background:#FFF;border-radius:1.5px;"></span></span>
        </div>`
      },
      shield: {
        w: '316px', h: '40px', r: '20px', pod: false,
        note: 'Ambient Room Shield + Speaker Anti-Echo: stay_silent ignores side conversations in your room; open-speaker gating keeps self-echo at 0%.',
        html: `<div style="display:flex;align-items:center;justify-content:space-between;height:100%;padding:0 14px;font-size:13px;">
          <span style="display:inline-flex;align-items:center;gap:9px;">
            <span style="font-family:var(--font-mono);font-size:11px;color:#A1A1A6;">|··|</span>
            <span style="font-weight:500;">Opal · Ignoring room talk</span>
          </span>
          <span style="color:#86868B;font-size:11.5px;">Shield</span>
        </div>`
      },
      expanded: {
        w: '412px', h: '264px', r: '30px', pod: false,
        note: 'Expanded Control Deck (436 px): unifies SMTC media transport, live agent step telemetry, spoken reply history, and quick text input.',
        html: `<div style="padding:16px 18px;display:flex;flex-direction:column;gap:12px;font-size:12.5px;">
          <div style="display:flex;align-items:center;justify-content:space-between;">
            <span style="font-weight:600;display:inline-flex;align-items:center;gap:6px;"><span style="width:6px;height:6px;border-radius:50%;background:#FFF;"></span>Opal <span style="color:#86868B;font-weight:400;">22:30</span></span>
            <span style="padding:3px 10px;border-radius:999px;background:#FF453A;color:#FFF;font-size:11px;font-weight:600;">Stop</span>
          </div>
          <div style="display:flex;align-items:center;justify-content:space-between;padding-bottom:10px;border-bottom:1px solid rgba(255,255,255,0.09);">
            <div style="display:flex;align-items:center;gap:10px;">
              <span style="width:36px;height:36px;border-radius:9px;background:radial-gradient(circle at 70% 30%,#86DCFF,#B83254 70%,#161A34);display:inline-block;"></span>
              <div><div style="font-weight:600;color:#FFF;">Starboy</div><div style="color:#86868B;font-size:11.5px;">The Weeknd · Spotify</div></div>
            </div>
            <span style="color:#78D2FF;font-family:var(--font-mono);">1:35 / 3:50</span>
          </div>
          <div style="display:flex;flex-direction:column;gap:6px;padding-bottom:10px;border-bottom:1px solid rgba(255,255,255,0.09);">
            <div style="display:flex;justify-content:space-between;"><span style="font-weight:500;">Antigravity · Headless Agent</span><span style="color:#A1A1A6;">3 / 5</span></div>
            <div style="height:4px;border-radius:2px;background:rgba(255,255,255,0.12);overflow:hidden;"><div style="width:60%;height:100%;background:#FFF;"></div></div>
          </div>
          <div style="background:rgba(255,255,255,0.05);border:1px solid rgba(255,255,255,0.10);border-radius:12px;padding:10px 12px;color:#D8DCE6;line-height:1.4;">
            Delegated headlessly to Antigravity &amp; Claude Code — 0 terminal tabs opened.
          </div>
        </div>`
      }
    };

    const setSim = key => {
      const s = STATES[key] || STATES.split;
      simCapsule.style.width = s.w;
      simCapsule.style.height = s.h;
      simCapsule.style.borderRadius = s.r;
      simCapsule.innerHTML = s.html;
      if (simPod) simPod.classList.toggle('is-hidden', !s.pod);
      if (simNote) simNote.textContent = s.note;
      document.querySelectorAll('.sim-tab').forEach(b => {
        b.classList.toggle('is-active', b.getAttribute('data-sim') === key);
      });
    };

    document.querySelectorAll('.sim-tab').forEach(btn => {
      btn.addEventListener('click', () => setSim(btn.getAttribute('data-sim')));
    });
    setSim('split');
  }

  // 5. 10-Episode Video Reel Switcher
  const reelVideo = document.getElementById('reelPlayer');
  const reelTitle = document.getElementById('reelNowTitle');
  if (reelVideo) {
    document.querySelectorAll('.ep-card').forEach(card => {
      card.addEventListener('click', () => {
        const src = card.getAttribute('data-src');
        const title = card.getAttribute('data-title');
        document.querySelectorAll('.ep-card').forEach(c => c.classList.remove('is-playing'));
        card.classList.add('is-playing');
        if (reelTitle) reelTitle.textContent = title;
        reelVideo.src = src;
        reelVideo.play().catch(() => {});
      });
    });
  }

  // 6. Interactive Operating Cost Calculator (pricing.html)
  const taskSlider = document.getElementById('taskSlider');
  if (taskSlider) {
    const outCount = document.getElementById('taskCountVal');
    const outMcp = document.getElementById('costMcpVal');
    const outOffline = document.getElementById('costOfflineVal');
    const outByok = document.getElementById('costByokVal');
    const outSaas = document.getElementById('costSaasVal');
    const updateCosts = () => {
      const n = parseInt(taskSlider.value, 10) || 300;
      outCount.textContent = `${n.toLocaleString()} tasks / month`;
      outMcp.textContent = '$0.00';
      outOffline.textContent = '$0.00';
      outByok.textContent = `$${(n * 0.003).toFixed(2)}`;
      outSaas.textContent = '$20.00 – $200.00';
    };
    taskSlider.addEventListener('input', updateCosts);
    updateCosts();
  }
})();
