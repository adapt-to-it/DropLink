(function () {
  const prefersReducedMotion = matchMedia('(prefers-reduced-motion: reduce)').matches;

  const section = document.querySelector('#how-it-works');
  if (!section) return;

  const tabs = section.querySelectorAll('.how__tab');
  const panels = section.querySelectorAll('.how__panel');
  const gallery = section.querySelector('.how__gallery');

  let currentIndex = 0;
  let sectionVisible = false;
  let manualPauseUntil = 0;
  const MANUAL_PAUSE_MS = 15000;
  const INTER_TAB_DELAY_MS = 1000;

  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

  tabs.forEach((tab, tabIndex) => {
    tab.addEventListener('click', () => {
      manualPauseUntil = Date.now() + MANUAL_PAUSE_MS;
      currentIndex = tabIndex;
      activateTab(tabIndex);
    });
  });

  function activateTab(index) {
    currentIndex = index;
    tabs.forEach((t, i) => {
      t.classList.toggle('is-active', i === index);
      t.setAttribute('aria-selected', i === index ? 'true' : 'false');
      t.tabIndex = i === index ? 0 : -1;
    });
    panels.forEach((panel) => {
      panel.classList.toggle('is-active', Number(panel.dataset.index) === index);
    });
    if (gallery) gallery.dataset.activeIndex = String(index);
  }

  async function animate(el, props, duration = 300) {
    if (!el) return;
    el.style.transition = `all ${duration}ms ease`;
    for (const [k, v] of Object.entries(props)) {
      el.style[k] = v;
    }
    await sleep(duration);
  }

  function q(root, selector) { return root.querySelector(selector); }
  function qa(root, selector) { return Array.from(root.querySelectorAll(selector)); }

  async function playLAN(root) {
    const peer = q(root, '[data-anim="peer-appear"]');
    const cursor = q(root, '[data-anim="cursor-click"]');
    const arrow = q(root, '[data-anim="lan-flow"]');
    const prompt = q(root, '[data-anim="prompt-show"]');
    const accept = q(root, '[data-anim="accept-click"]');
    const progress = q(root, '[data-anim="progress-show"]');
    const fill = q(root, '[data-anim="progress-fill"]');
    const recvPeers = q(root, '[data-anim="recv-peers"]');

    [peer, cursor, arrow, prompt, progress].forEach((el) => {
      if (!el) return;
      el.style.transition = 'none';
      el.style.opacity = '0';
      el.style.transform = '';
    });
    if (recvPeers) recvPeers.classList.remove('is-hidden');
    if (fill) { fill.style.transition = 'none'; fill.style.width = '0%'; }
    await sleep(50);

    await animate(peer, { opacity: '1', transform: 'translateY(0)' }, 400);
    await sleep(300);
    await animate(cursor, { opacity: '1' }, 200);
    await sleep(200);
    await animate(cursor, { transform: 'scale(0.7)' }, 100);
    await animate(cursor, { transform: 'scale(1)' }, 100);
    await animate(cursor, { opacity: '0' }, 150);
    await animate(arrow, { opacity: '1' }, 200);
    await sleep(400);
    if (recvPeers) recvPeers.classList.add('is-hidden');
    await sleep(300);
    await animate(prompt, { opacity: '1', transform: 'scale(1)' }, 300);
    await animate(arrow, { opacity: '0' }, 150);
    await sleep(400);
    if (accept) {
      accept.style.transition = 'transform 150ms ease, box-shadow 150ms ease';
      accept.style.transform = 'scale(1.1)';
      accept.style.boxShadow = '0 0 12px rgba(51,230,128,0.6)';
      await sleep(200);
      accept.style.transform = 'scale(1)';
      accept.style.boxShadow = '';
      await sleep(200);
    }
    await animate(prompt, { opacity: '0' }, 200);
    await animate(progress, { opacity: '1' }, 200);
    if (fill) {
      fill.style.transition = 'width 1.8s cubic-bezier(0.4, 0, 0.2, 1)';
      fill.style.width = '100%';
      await sleep(2000);
    }
  }

  async function playInternet(root) {
    const file = q(root, '[data-anim="file-drag"]');
    const codeLabel = q(root, '[data-anim="code-label"]');
    const code = q(root, '[data-anim="code-show"]');
    const pills = q(root, '[data-anim="pills-type"]');
    const pillEls = qa(root, '.demo-net__pill');
    const btn = q(root, '[data-anim="download-btn"]');
    const progress = q(root, '[data-anim="net-progress"]');
    const fill = q(root, '.demo-device--receiver [data-anim="progress-fill"]');
    const codeChars = qa(root, '.demo-net__code-char');

    [file, codeLabel, code, pills, btn, progress].forEach((el) => {
      if (!el) return;
      el.style.transition = 'none';
      el.style.opacity = '0';
      el.style.transform = '';
    });
    pillEls.forEach((p) => { p.textContent = ''; p.classList.remove('is-filled', 'is-active'); });
    if (fill) { fill.style.transition = 'none'; fill.style.width = '0%'; }
    codeChars.forEach((c) => {
      c.style.transition = 'none';
      c.style.opacity = '0';
      c.style.transform = 'scale(0.5)';
    });
    await sleep(50);

    if (file) {
      file.style.transition = 'none';
      file.style.transform = 'translateX(-50%) translateY(-20px)';
      file.style.opacity = '0';
      await sleep(50);
      file.style.transition = 'all 500ms ease';
      file.style.transform = 'translateX(-50%) translateY(0)';
      file.style.opacity = '1';
    }
    await sleep(600);
    await animate(codeLabel, { opacity: '1' }, 200);
    await animate(code, { opacity: '1' }, 200);
    for (const c of codeChars) {
      c.style.transition = 'opacity 120ms ease, transform 120ms ease';
      c.style.opacity = '1';
      c.style.transform = 'scale(1)';
      await sleep(150);
    }
    await sleep(400);
    await animate(pills, { opacity: '1' }, 200);
    const codeStr = ['A', '7', 'K', '2', 'M', '9'];
    for (let i = 0; i < pillEls.length; i++) {
      pillEls[i].classList.add('is-active');
      await sleep(150);
      pillEls[i].textContent = codeStr[i];
      pillEls[i].classList.remove('is-active');
      pillEls[i].classList.add('is-filled');
      await sleep(100);
    }
    await sleep(300);
    await animate(btn, { opacity: '1', transform: 'scale(1)' }, 250);
    await sleep(200);
    if (btn) {
      btn.style.transition = 'transform 120ms ease';
      btn.style.transform = 'scale(0.95)';
      await sleep(120);
      btn.style.transform = 'scale(1)';
    }
    await sleep(200);
    await animate(progress, { opacity: '1' }, 200);
    if (fill) {
      fill.style.transition = 'width 1.8s cubic-bezier(0.4, 0, 0.2, 1)';
      fill.style.width = '100%';
      await sleep(2000);
    }
  }

  async function playBrowser(root) {
    const file = q(root, '[data-anim="file-drag"]');
    const codeLabel = q(root, '[data-anim="code-label"]');
    const link = q(root, '[data-anim="code-show"]');
    const urlEl = q(root, '[data-anim="url-type"]');
    const caret = q(root, '[data-anim="url-caret"]');
    const content = q(root, '[data-anim="web-ui-show"]');
    const dl = q(root, '[data-anim="browser-dl"]');
    const browserProgress = q(root, '[data-anim="browser-progress"]');
    const fill = q(root, '.demo-browser-window [data-anim="progress-fill"]');

    [file, codeLabel, link, content, browserProgress].forEach((el) => {
      if (!el) return;
      el.style.transition = 'none';
      el.style.opacity = '0';
      el.style.transform = '';
    });
    if (urlEl) urlEl.textContent = '';
    if (caret) caret.style.opacity = '1';
    if (fill) { fill.style.transition = 'none'; fill.style.width = '0%'; }
    await sleep(50);

    if (file) {
      file.style.transition = 'none';
      file.style.transform = 'translateX(-50%) translateY(-20px)';
      file.style.opacity = '0';
      await sleep(50);
      file.style.transition = 'all 500ms ease';
      file.style.transform = 'translateX(-50%) translateY(0)';
      file.style.opacity = '1';
    }
    await sleep(600);
    await animate(codeLabel, { opacity: '1' }, 200);
    await animate(link, { opacity: '1' }, 200);
    await sleep(400);
    const url = '192.168.1.42:7878';
    for (const char of url) {
      if (urlEl) urlEl.textContent += char;
      await sleep(60);
    }
    await sleep(300);
    if (caret) caret.style.opacity = '0';
    await animate(content, { opacity: '1' }, 300);
    await sleep(500);
    if (dl) {
      dl.style.transition = 'transform 120ms ease, box-shadow 120ms ease';
      dl.style.transform = 'scale(0.9)';
      await sleep(150);
      dl.style.transform = 'scale(1)';
    }
    await sleep(200);
    await animate(browserProgress, { opacity: '1' }, 200);
    if (fill) {
      fill.style.transition = 'width 1.8s cubic-bezier(0.4, 0, 0.2, 1)';
      fill.style.width = '100%';
      await sleep(2000);
    }
  }

  const runningLoops = new WeakMap();

  async function playDemoOnce(demo) {
    const mode = demo.dataset.demo;
    try {
      if (mode === 'lan') await playLAN(demo);
      else if (mode === 'internet') await playInternet(demo);
      else if (mode === 'browser') await playBrowser(demo);
    } catch (e) {
      console.warn('demo animation error', e);
    }
  }

  async function playDemoLoop(demo, tabIndex) {
    const prev = runningLoops.get(demo);
    if (prev) prev.stop = true;
    const token = { stop: false };
    runningLoops.set(demo, token);

    while (!token.stop) {
      await playDemoOnce(demo);
      if (token.stop) break;
      await sleep(INTER_TAB_DELAY_MS);
      if (token.stop) break;

      if (!sectionVisible) break;
      if (Date.now() < manualPauseUntil) {
        await sleep(250);
        continue;
      }
      const nextIndex = (tabIndex + 1) % tabs.length;
      if (nextIndex !== currentIndex) {
        activateTab(nextIndex);
        syncActiveLoop();
        return;
      }
    }
  }

  function syncActiveLoop() {
    panels.forEach((panel) => {
      const demo = panel.querySelector('.how__demo');
      if (!demo) return;
      const isActive = panel.classList.contains('is-active');
      if (isActive && sectionVisible && !prefersReducedMotion) {
        const running = runningLoops.get(demo);
        if (!running || running.stop) {
          playDemoLoop(demo, Number(panel.dataset.index));
        }
      } else {
        const running = runningLoops.get(demo);
        if (running) running.stop = true;
      }
    });
  }

  const observer = new IntersectionObserver((entries) => {
    entries.forEach((entry) => {
      sectionVisible = entry.isIntersecting;
      syncActiveLoop();
    });
  }, { threshold: 0.15 });

  observer.observe(section);

  // ---- Swipe horizontal: naviga le tab con pointer gestures ----
  if (gallery && typeof window.PointerEvent !== 'undefined') {
    const SWIPE_THRESHOLD = 40; // px
    const SWIPE_VERT_TOLERANCE = 60; // px: oltre questo consideriamo scroll verticale
    const SWIPE_MAX_TIME = 700; // ms: oltre, gesto ignorato
    let startX = 0;
    let startY = 0;
    let startTime = 0;
    let tracking = false;
    let pointerId = null;

    gallery.addEventListener('pointerdown', (e) => {
      // Solo touch/pen: il mouse desktop non deve attivare lo swipe.
      if (e.pointerType !== 'touch' && e.pointerType !== 'pen') return;
      tracking = true;
      pointerId = e.pointerId;
      startX = e.clientX;
      startY = e.clientY;
      startTime = Date.now();
    });

    gallery.addEventListener('pointermove', (e) => {
      if (!tracking || e.pointerId !== pointerId) return;
      const dx = e.clientX - startX;
      const dy = e.clientY - startY;
      // Se il gesto è chiaramente verticale, abbandona (lascia lo scroll).
      if (Math.abs(dy) > SWIPE_VERT_TOLERANCE && Math.abs(dy) > Math.abs(dx)) {
        tracking = false;
      }
    });

    const endSwipe = (e) => {
      if (!tracking || e.pointerId !== pointerId) return;
      tracking = false;
      const dx = e.clientX - startX;
      const dy = e.clientY - startY;
      const elapsed = Date.now() - startTime;
      if (elapsed > SWIPE_MAX_TIME) return;
      if (Math.abs(dx) < SWIPE_THRESHOLD) return;
      if (Math.abs(dy) > Math.abs(dx)) return; // gesto piu verticale che orizzontale

      const dir = dx < 0 ? 1 : -1; // swipe left = next, right = prev
      const next = (currentIndex + dir + tabs.length) % tabs.length;
      manualPauseUntil = Date.now() + MANUAL_PAUSE_MS;
      activateTab(next);
      syncActiveLoop();
    };

    gallery.addEventListener('pointerup', endSwipe);
    gallery.addEventListener('pointercancel', () => { tracking = false; });
    gallery.addEventListener('pointerleave', () => { tracking = false; });
  }

  if (prefersReducedMotion) {
    activateTab(0);
  }
})();
