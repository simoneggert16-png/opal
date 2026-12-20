/* Opal Website Interactive Controllers:
   - Fail-safe entrance release (.appear -> .is-in)
   - Mobile accessible burger menu
   - Clipboard copy buttons
   - Interactive Opal Setup Wizard Popup Modal (1-click consumer onboarding preview!)
   - Interactive 6-State Opal Dynamic Island Simulator
   - 10-Episode Distinct-Design Video Reel Player & Cost Calculator */
(() => {
  const appears = document.querySelectorAll('.appear');
  appears.forEach(el => {
    el.addEventListener('animationend', () => el.classList.add('is-in'), { once: true });
  });
  requestAnimationFrame(() => requestAnimationFrame(() => {
    appears.forEach(el => {
      if (!el.getAnimations || el.getAnimations().length === 0) el.classList.add('is-in');
    });
  }));

  // Mobile menu toggle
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

  // Copy buttons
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

  // Interactive Consumer Setup Popup Modal (matches real SetupWizardWindow.xaml!)
  const modal = document.getElementById('setupModal');
  const toast = document.getElementById('liveIslandToast');
  if (modal) {
    const openBtns = document.querySelectorAll('[data-open-setup]');
    const closeBtns = modal.querySelectorAll('[data-close-setup]');
    const optVoice = document.getElementById('optVoiceMode');
    const optFree = document.getElementById('optFreeMode');
    const keyWrap = document.getElementById('wizKeyWrap');
    const statusTxt = document.getElementById('wizStatusText');
    const finishBtn = document.getElementById('wizFinishBtn');

    const openModal = () => { modal.classList.add('is-open'); };
    const closeModal = () => { modal.classList.remove('is-open'); };

    openBtns.forEach(b => b.addEventListener('click', e => { e.preventDefault(); openModal(); }));
    closeBtns.forEach(b => b.addEventListener('click', closeModal));
    modal.addEventListener('click', e => { if (e.target === modal) closeModal(); });
    window.addEventListener('keydown', e => { if (e.key === 'Escape') closeModal(); });

    if (optVoice && optFree) {
      optVoice.addEventListener('click', () => {
        optVoice.classList.add('is-selected');
        optFree.classList.remove('is-selected');
        if (keyWrap) keyWrap.style.opacity = '1';
        if (statusTxt) statusTxt.textContent = 'Instant Voice selected (Free Google AI Studio tier or BYOK)';
      });
      optFree.addEventListener('click', () => {
        optFree.classList.add('is-selected');
        optVoice.classList.remove('is-selected');
        if (keyWrap) keyWrap.style.opacity = '0.38';
        if (statusTxt) statusTxt.textContent = '✓ $0.00 Free Local Mode selected — zero API costs forever';
      });
    }

    if (finishBtn) {
      finishBtn.addEventListener('click', () => {
        closeModal();
        if (toast) {
          toast.classList.add('is-visible');
          setTimeout(() => toast.classList.remove('is-visible'), 4200);
        }
      });
    }
  }

  // Interactive Opal Dynamic Island State Simulator
  const simCapsule = document.getElementById('simCapsule');
  const simPod = document.getElementById('simPod');
  const simNote = document.getElementById('simCaption');
  if (simCapsule) {
    const STATES = {
      idle: {
        w: '176px', h: '40px', r: '20px', pod: false,
        note: 'Everyday Idle: sits quietly at the top of Windows 11 and never steals window focus while you work or browse.',
        html: `<div style="display:flex;align-items:center;justify-content:space-between;height:100%;padding:0 16px;font-size:13px;font-weight:500;">
          <span style="display:inline-flex;align-items:center;gap:8px;"><span style="width:7px;height:7px;border-radius:50%;background:#30D158;"></span>Opal <span style="color:#86868B;font-variant-numeric:tabular-nums;">22:30</span></span>
          <span style="color:#A1A1A6;font-size:12px;">Ready</span>
        </div>`
      },
      chores: {
        w: '344px', h: '40px', r: '20px', pod: false,
        note: 'Everyday Chores: say "Clean up my Downloads" or "Put these PDF bills into my table" — Opal does the clicking for you.',
        html: `<div style="display:flex;align-items:center;justify-content:space-between;height:100%;padding:0 14px;font-size:13px;">
          <span style="display:inline-flex;align-items:center;gap:9px;">
            <span style="font-family:var(--font-mono);font-size:11px;color:#FFF;">||||</span>
            <span style="font-weight:500;">Opal · Sorting 214 files in Downloads</span>
          </span>
          <span style="color:#30D158;font-size:12px;font-weight:600;">88%</span>
        </div>`
      },
      media: {
        w: '296px', h: '40px', r: '20px', pod: false,
        note: 'Live Music & Media: shows Spotify, Apple Music, or YouTube playback right in the island with one-click pause and skip.',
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
        note: 'Dual-Island Split: tracks an active background task while keeping your Spotify album art in a detached optical-glass pod.',
        html: `<div style="display:flex;align-items:center;justify-content:space-between;height:100%;padding:0 14px;font-size:13px;">
          <span style="display:inline-flex;align-items:center;gap:9px;">
            <span style="width:15px;height:15px;border-radius:50%;border:2px solid #FFF;border-right-color:rgba(255,255,255,0.2);display:inline-block;"></span>
            <span style="font-weight:500;">Filling 5 PDF bills into Budget</span>
          </span>
          <span style="color:#A1A1A6;font-variant-numeric:tabular-nums;font-size:12.5px;">4/5</span>
        </div>`
      },
      shield: {
        w: '316px', h: '40px', r: '20px', pod: false,
        note: 'Ambient Room Shield: stays quiet when a friend or family member talks to you in the room, and vanishes in fullscreen games.',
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
        note: 'Expanded Control Deck: hover or click the island anytime for music controls, live task progress, and typed or spoken requests.',
        html: `<div style="padding:16px 18px;display:flex;flex-direction:column;gap:12px;font-size:12.5px;">
          <div style="display:flex;align-items:center;justify-content:space-between;">
            <span style="font-weight:600;display:inline-flex;align-items:center;gap:6px;"><span style="width:6px;height:6px;border-radius:50%;background:#30D158;"></span>Opal <span style="color:#86868B;font-weight:400;">22:30</span></span>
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
            <div style="display:flex;justify-content:space-between;"><span style="font-weight:500;">Downloads Cleanup · Complete</span><span style="color:#30D158;">214 / 214</span></div>
            <div style="height:4px;border-radius:2px;background:rgba(255,255,255,0.12);overflow:hidden;"><div style="width:100%;height:100%;background:#30D158;"></div></div>
          </div>
          <div style="background:rgba(255,255,255,0.05);border:1px solid rgba(255,255,255,0.10);border-radius:12px;padding:10px 12px;color:#D8DCE6;line-height:1.4;">
            Sorted 214 files into Invoices, Photos, Study Docs, and Archives.
          </div>
        </div>`
      }
    };

    const setSim = key => {
      const s = STATES[key] || STATES.chores;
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
    setSim('chores');
  }

  // 10-Episode Video Reel Switcher
  const reelVideo = document.getElementById('reelPlayer');
  const reelTitle = document.getElementById('reelNowTitle');
  if (reelVideo) {
    document.querySelectorAll('.ep-card').forEach(card => {
      card.addEventListener('click', () => {
        const src = card.getAttribute('data-src');
        const poster = card.getAttribute('data-poster');
        const title = card.getAttribute('data-title');
        document.querySelectorAll('.ep-card').forEach(c => c.classList.remove('is-playing'));
        card.classList.add('is-playing');
        if (reelTitle) reelTitle.textContent = title;
        if (poster) reelVideo.poster = poster;
        reelVideo.src = src;
        reelVideo.play().catch(() => {});
      });
    });
  }

  // Cost Calculator (pricing.html)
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
