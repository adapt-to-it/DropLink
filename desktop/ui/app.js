// Nucleo del pannello: utilità comuni e registri di schermate, sezioni, azioni, eventi e drop.
// Ogni modulo (lan.js, share.js, remote.js) si registra qui; DL.start() parte dopo tutti gli script.
window.DL = (function () {
  'use strict';

  const screens = []; // { rank, when, view }: vince la prima, per rank crescente, con when() vero
  const sections = []; // { rank, view }: la home le concatena per rank crescente
  const actions = {}; // data-action -> fn(el)
  const handlers = {}; // tipo evento del core -> [fn(data)]
  const drops = {}; // data-drop -> fn(paths, el)
  const state = {}; // stato condiviso tra moduli (es. state.codeMode)
  let notice = null, noticeTimer = null, lastHeight = 0, lastRender = 0, renderTimer = null;
  const cache = {};

  const invoke = (cmd, args) => window.__TAURI__.core.invoke(cmd, args);
  const esc = (v) => String(v == null ? '' : v).replace(/[&<>"']/g, (c) =>
    ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
  function fmtBytes(n) {
    const u = ['B', 'KB', 'MB', 'GB'];
    let v = Math.max(0, Number(n) || 0), i = 0;
    while (v >= 1024 && i < u.length - 1) { v /= 1024; i += 1; }
    return '\u2066' + v.toFixed(1) + ' ' + u[i] + '\u2069'; // isolato da sinistra a destra: in arabo resta «2.8 GB»
  }
  function fmtEta(secs) {
    if (secs == null || !isFinite(secs)) return '—';
    const s = Math.max(0, Math.round(secs));
    return Math.floor(s / 60) + ':' + String(s % 60).padStart(2, '0');
  }
  const baseName = (p) => String(p).split(/[\\/]/).pop();
  // Impostazioni scritte dalla finestra Impostazioni (settings.js): stessa origine, stesso localStorage.
  const setting = (key) => localStorage.getItem('dl.' + key) === '1';
  const once = (key, cmd) => (cache[key] ??= invoke(cmd));
  const displayName = () => once('name', 'get_display_name');
  const downloadsDir = () => once('dl', 'get_downloads_dir');

  // Finestra principale: registri propri (main.js), stesso stato e stesse azioni del pannello.
  const mainScreens = [], mainSections = [];
  function view() {
    const sc = state.main ? mainScreens : screens, se = state.main ? mainSections : sections;
    const s = [...sc].sort((a, b) => a.rank - b.rank).find((x) => x.when());
    // La radice della schermata prende chiave e transizione: stessa chiave, stessa schermata che cambia.
    const home = () => [...se].sort((a, b) => a.rank - b.rank).map((x) => x.view()).join('');
    // Uno sheet resta sopra la home (come .sheet di SwiftUI): fondale e pannello si animano da soli.
    const sheet = s?.fx === 'sheet';
    const body = s ? (sheet ? home() : '') +
      s.view().replace('<div', '<div data-k="s' + s.rank + '" data-fx="' + (sheet ? 'group' : s.fx || 'fade') + '"') : home();
    return (notice ? '<div class="notice">' + esc(notice) + '</div>' : '') + body;
  }
  function render() {
    clearTimeout(renderTimer);
    renderTimer = null;
    lastRender = Date.now();
    const content = document.getElementById('content');
    if (state.main) { // finestra principale: morph e animazioni come SwiftUI
      const rects = new Map([...content.querySelectorAll('[data-k]')].map((el) => [el, el.getBoundingClientRect()]));
      const next = document.createElement('div');
      next.innerHTML = view();
      morph(content, next, rects);
      if (motion) slide(content, rects);
    } else content.innerHTML = view();
    document.body.dataset.mode = state.shareView?.().mode || ''; // colora lo sfondo della finestra principale
    const h = document.getElementById('panel').offsetHeight;
    if (!state.main && h !== lastHeight) { lastHeight = h; invoke('panel_fit', { height: h }).catch(() => {}); }
    if (state.main) sendHoles();
  }
  // Finestra principale: la vista nativa sopra la pagina trascina la finestra da ogni punto, tranne
  // sopra i controlli, i cui rettangoli le arrivano da qui (dopo render, animazioni e resize).
  const CONTROLS = 'button, a, input, textarea, select, label, [data-action], [data-drop], .drop-zone';
  let lastHoles = '';
  function sendHoles() {
    requestAnimationFrame(() => {
      const holes = [...document.querySelectorAll(CONTROLS)].map((el) => el.getBoundingClientRect())
        .filter((r) => r.width && r.height).map((r) => [r.x, r.y, r.width, r.height]);
      const json = JSON.stringify(holes);
      if (json !== lastHoles) { lastHoles = json; invoke('set_drag_holes', { rects: holes }).catch(() => {}); }
    });
  }
  for (const ev of ['transitionend', 'animationend', 'resize']) addEventListener(ev, () => state.main && sendHoles());
  // Windows e Linux non hanno la vista nativa: la finestra principale si trascina da qui.
  if (!document.documentElement.classList.contains('macos')) addEventListener('mousedown', (e) => {
    if (!state.main || e.button !== 0 || e.target.closest(CONTROLS + ', .win-ctl')) return;
    const drag = () => window.__TAURI__.window.getCurrentWindow().startDragging();
    // GTK: dopo startDragging la webview non consegna più i tasti (Esc). Su Linux
    // il trascinamento parte solo se il mouse si muove col tasto premuto (BUG-25).
    if (!document.documentElement.classList.contains('linux')) return drag();
    addEventListener('mousemove', (m) => m.buttons & 1 && drag(), { once: true });
  });
  // Finestra principale: il DOM si aggiorna in place, così le transizioni CSS (interruttori, frecce)
  // partono e i campi tengono fuoco e testo. Gli elementi con data-k entrano ed escono con la
  // transizione di data-fx e, se restano, scivolano nella nuova posizione (come SwiftUI).
  const motion = !matchMedia('(prefers-reduced-motion: reduce)').matches;
  function spring(response, damping) { // la curva di Animation.spring(response:dampingFraction:)
    const w = 2 * Math.PI / response, a = damping * w, wd = w * Math.sqrt(1 - damping * damping);
    const dur = Math.log(1000) / a, pts = [];
    for (let i = 0; i <= 40; i++) {
      const t = dur * i / 40;
      pts.push((1 - Math.exp(-a * t) * (Math.cos(wd * t) + a / wd * Math.sin(wd * t))).toFixed(4));
    }
    return { duration: dur * 1000, easing: 'linear(' + pts.join(',') + ')' };
  }
  const SPRING = spring(0.35, 0.85); // ContentView: .spring(response: 0.35, dampingFraction: 0.85)
  const FX = { // [inserimento, rimozione] delle transizioni native
    ltr: ['translateX(-100%)', 'translateX(100%)'], rtl: ['translateX(100%)', 'translateX(-100%)'],
    top: ['translateY(-100%)'], bottom: ['translateY(100%)'], scale: ['scale(0)'], fade: ['none'],
  };
  // Un gruppo non si anima: si animano i suoi figli con data-k, ognuno con la propria transizione.
  const targets = (el) => el.dataset.fx !== 'group' ? [el]
    : [...el.querySelectorAll('[data-k]')].filter((d) => d.parentElement.closest('[data-k]') === el);
  function play(el, out) {
    const anims = targets(el).map((t) => {
      const fx = FX[t.dataset.fx] || FX.fade, hidden = { opacity: 0, transform: (out && fx[1]) || fx[0] };
      const kf = [hidden, { opacity: 1, transform: 'none' }];
      return t.animate(out ? kf.reverse() : kf, { ...SPRING, fill: out ? 'forwards' : 'none' });
    });
    // A finestra coperta WebKit ferma la timeline: senza questo la schermata uscente resta sopra
    // e quella nuova resta trasparente finché la finestra non torna davanti (BUG-15).
    setTimeout(() => anims.forEach((a) => a.finish()), 1000);
    return Promise.all(anims.map((a) => a.finished)).finally(sendHoles); // le animazioni JS non emettono animationend: i controlli si rimisurano qui
  }
  function leave(o, rects) {
    const r = o.nodeType === 1 && motion && rects.get(o);
    if (!r) return o.remove();
    Object.assign(o.style, { position: 'fixed', left: r.left + 'px', top: r.top + 'px', width: r.width + 'px',
      height: r.height + 'px', margin: 0, boxSizing: 'border-box', pointerEvents: 'none' });
    document.body.append(o);
    play(o, true).finally(() => o.remove());
  }
  function patch(o, n, rects) {
    if (o.nodeType !== 1) { if (o.nodeValue !== n.nodeValue) o.nodeValue = n.nodeValue; return; }
    if (o.tagName === 'INPUT' && n.hasAttribute('value') && o.value !== n.value) o.value = n.value;
    if (o.isEqualNode(n)) return;
    for (const a of [...o.attributes]) if (!n.hasAttribute(a.name)) o.removeAttribute(a.name);
    for (const a of [...n.attributes]) if (o.getAttribute(a.name) !== a.value) o.setAttribute(a.name, a.value);
    morph(o, n, rects);
  }
  function morph(live, next, rects) {
    const old = [...live.childNodes];
    let j = 0;
    for (const n of [...next.childNodes]) {
      const k = n.dataset?.k;
      const m = k ? old.findIndex((o, x) => x >= j && o.dataset?.k === k)
        : old[j] && !old[j].dataset?.k && old[j].nodeName === n.nodeName ? j : -1;
      if (m < 0) { live.insertBefore(n, old[j] || null); if (k && motion) play(n, false); continue; }
      while (j < m) leave(old[j++], rects);
      patch(old[j++], n, rects);
    }
    while (j < old.length) leave(old[j++], rects);
  }
  function slide(content, rects) { // FLIP: chi resta parte dalla posizione di prima
    const moved = new Map();
    for (const el of content.querySelectorAll('[data-k]')) {
      const r = rects.get(el);
      if (!r) continue;
      const now = el.getBoundingClientRect(), up = moved.get(el.parentElement.closest('[data-k]')) || [0, 0];
      const d = [r.left - now.left, r.top - now.top], dx = d[0] - up[0], dy = d[1] - up[1];
      moved.set(el, d);
      if (Math.abs(dx) + Math.abs(dy) > 0.5) el.animate([{ transform: `translate(${dx}px,${dy}px)` }, { transform: 'none' }], SPRING).finished.then(sendHoles);
    }
  }
  function renderThrottled() { // al massimo 4 render al secondo
    const wait = 250 - (Date.now() - lastRender);
    if (wait <= 0) render();
    else if (renderTimer === null) renderTimer = setTimeout(render, wait);
  }
  function flash(text) {
    notice = text;
    clearTimeout(noticeTimer);
    noticeTimer = setTimeout(() => { notice = null; render(); }, 4000);
    render();
  }

  // Trascinamento di file da Finder: Tauri dà i percorsi, l'elemento sotto il cursore ha data-drop.
  let over = null;
  // Su macOS e Linux wry passa la posizione già in punti della finestra, anche se Tauri la chiama fisica;
  // su Windows sono pixel, da dividere per la scala dello schermo.
  // data-spring: azione eseguita se il file resta sopra l'elemento per 100 ms (apre una sezione chiusa).
  let springTimer;
  function dropTarget(pos) {
    const k = document.documentElement.classList.contains('windows') ? devicePixelRatio : 1;
    const el = document.elementFromPoint(pos.x / k, pos.y / k);
    return el && el.closest('[data-drop], [data-spring]');
  }
  function onDrag(e) {
    const p = e.payload;
    const el = p.type === 'leave' ? null : dropTarget(p.position);
    if (over !== el) {
      over?.classList.remove('drop-target'); el?.classList.add('drop-target'); over = el;
      clearTimeout(springTimer);
      if (el?.dataset.spring) springTimer = setTimeout(() => actions[el.dataset.spring]?.(el), 100);
    }
    state.dragging = p.type === 'enter' || p.type === 'over';
    if (p.type === 'drop' && el) { el.classList.remove('drop-target'); over = null; drops[el.dataset.drop]?.(p.paths, el); }
  }

  async function start() {
    const t = window.__TAURI__;
    await t.event.listen('droplink-event', (e) => {
      let ev;
      try { ev = JSON.parse(e.payload); } catch (_) { return; }
      (handlers[ev.type] || []).forEach((fn) => fn(ev.data || {}));
      ev.type === 'transfer_progress' ? renderThrottled() : render();
    });
    await t.event.listen('panel-shown', () => {
      const p = document.getElementById('panel');
      p.classList.remove('enter'); void p.offsetWidth; p.classList.add('enter');
    });
    // Accetta o Rifiuta dalla notifica di sistema (macos.rs): stesse azioni dei pulsanti del pannello.
    await t.event.listen('dl-notification', ({ payload: [action, id] }) => actions[action]?.({ dataset: { id } }));
    await t.webviewWindow.getCurrentWebviewWindow().onDragDropEvent(onDrag);
    document.addEventListener('click', (e) => {
      const el = e.target.closest('[data-action]');
      if (el && !el.disabled) actions[el.dataset.action]?.(el);
    });
    // Lo stesso documento fa da pannello e da finestra principale: body.main e state.main scelgono il layout.
    await t.event.listen('dl-mode', (e) => {
      state.main = e.payload === 'main';
      document.body.classList.toggle('main', state.main);
      lastHeight = 0;
      render();
    });
    document.addEventListener('keydown', (e) => {
      if (e.key !== 'Escape') return;
      // Nella finestra principale Esc chiude il riepilogo di fine trasferimento, come «Fatto».
      if (state.main) document.querySelector('.mf-done')?.click();
      else invoke('hide_panel').catch(() => {});
    });
    actions.quit = () => invoke('quit_app').catch(() => {});
    actions['open-app'] = () => invoke('open_main').catch((e) => flash(DL.errorText(String(e))));
    actions['open-settings'] = () => invoke('open_settings').catch((e) => flash(DL.errorText(String(e))));
    document.getElementById('panel').classList.add('enter');
    render();
    invoke('replay_events').catch(() => {});
    // "Password obbligatoria" la applica il core: gli si manda a ogni cambio della finestra Impostazioni.
    const syncRequirePassword = () => invoke('set_require_password', { required: setting('requirePassword') }).catch(() => {});
    addEventListener('storage', () => { syncRequirePassword(); render(); });
    invoke('open_main').catch(() => {}); // come la nativa: all'avvio si apre la finestra principale
    await state.boot(); // splash: permessi e avvio del core (splash.js)
    syncRequirePassword();
    // Deep link droplink://receive/: arrivato anche prima della fine dell'avvio, lo prende ora.
    const deepLink = () => invoke('take_deep_link').then(async (c) => {
      if (!c) return;
      await actions['receive-start'](); // come startReceiving() della nativa
      state.setRemoteInput(c); // il testo si vede nel campo, lo scaricamento parte da Scarica
      render();
    });
    await t.event.listen('deep-link', deepLink);
    deepLink();
  }

  return {
    invoke, esc, fmtBytes, fmtEta, baseName, setting, displayName, downloadsDir, render, renderThrottled, flash, state, start,
    screen: (rank, when, view) => screens.push({ rank, when, view }),
    section: (rank, view) => sections.push({ rank, view }),
    mainScreen: (rank, when, view, fx) => mainScreens.push({ rank, when, view, fx }),
    mainSection: (rank, view) => mainSections.push({ rank, view }),
    action: (name, fn) => { actions[name] = fn; },
    run: (name, el) => actions[name]?.(el),
    on: (type, fn) => (handlers[type] ??= []).push(fn),
    drop: (name, fn) => { drops[name] = fn; },
  };
})();
