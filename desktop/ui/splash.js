// Vista di caricamento della finestra principale: la sequenza di avvio della nativa Mac (SplashView)
// e, prima di ogni richiesta di sistema, la card che spiega il permesso, come su iOS (SplashViewModel).
(function () {
  'use strict';
  const svg = (d, cls = '') => '<svg class="sp-ico ' + cls + '" viewBox="0 0 24 24" aria-hidden="true">' + d + '</svg>';
  const STEPS = [
    ['perm', 'Permessi', '<path d="M12 3l7 3v5c0 4.5-3 8-7 10-4-2-7-5.5-7-10V6z"/><path d="M9 12l2 2 4-4"/>'],
    ['server', 'Server avviato', '<rect x="4" y="4" width="16" height="6" rx="1.5"/><rect x="4" y="14" width="16" height="6" rx="1.5"/><path d="M8 7h.01M8 17h.01"/>'],
    ['disc', 'Annuncio sulla rete', '<circle cx="12" cy="12" r="1.5"/><path d="M8.5 8.5a5 5 0 0 0 0 7M15.5 8.5a5 5 0 0 1 0 7M5.6 5.6a9 9 0 0 0 0 12.8M18.4 5.6a9 9 0 0 1 0 12.8"/>'],
    ['browse', 'Ricerca dispositivi', '<circle cx="10.5" cy="10.5" r="6"/><path d="M15 15l5 5"/>'],
  ];
  // Testi della card come PermissionPrompt di iOS; la posizione serve su Mac per il nome Wi-Fi.
  const CARDS = {
    network: ['Rete locale', 'DropLink usa la rete locale per trovare i dispositivi vicini e trasferire i file direttamente.',
      '<path d="M2 9a15 15 0 0 1 20 0M5 12.5a10 10 0 0 1 14 0M8.5 16a5 5 0 0 1 7 0"/><path d="M12 19.5h.01"/>'],
    notifications: ['Notifiche', 'DropLink ti avvisa quando un dispositivo ti invia un file e quando un trasferimento finisce.',
      '<path d="M6 16V11a6 6 0 0 1 12 0v5l1.5 2h-15z"/><path d="M10 20.5a2 2 0 0 0 4 0"/>'],
    location: ['Posizione', 'macOS dà il nome della rete Wi-Fi solo alle app con il permesso di posizione. DropLink lo usa per mostrarti su quale rete sei, e nient\'altro.',
      '<path d="M12 21s-6.5-6-6.5-11a6.5 6.5 0 0 1 13 0c0 5-6.5 11-6.5 11z"/><circle cx="12" cy="10" r="2.3"/>'],
  };
  const GLYPH = {
    pending: svg('<circle cx="12" cy="12" r="8"/>', 'sp-pending'),
    running: '<span class="sp-spin"></span>',
    done: svg('<circle cx="12" cy="12" r="9" fill="currentColor" stroke="none"/><path d="M8 12.5l2.7 2.7L16 10" stroke="#14141f" stroke-width="2.4"/>', 'sp-done'),
    failed: svg('<circle cx="12" cy="12" r="9" fill="currentColor" stroke="none"/><path d="M9 9l6 6M15 9l-6 6" stroke="#14141f" stroke-width="2.4"/>', 'sp-failed'),
  };
  const st = {};
  let card = null, resume = null, ready = false, done = false;
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const set = (k, v) => { st[k] = v; DL.render(); };
  const explain = (kind) => new Promise((r) => { card = kind; resume = r; DL.render(); });
  DL.action('perm-continue', () => { card = null; DL.render(); resume?.(); });

  function view() {
    const rows = STEPS.map(([k, label, icon]) => {
      const s = st[k] || 'pending';
      return '<div class="sp-row sp-' + s + '">' + GLYPH[s] + svg(icon, 'sp-step') + '<span>' + label + '</span></div>';
    }).join('');
    const c = card && CARDS[card];
    return '<div class="sp' + (c ? ' sp-blur' : '') + '"><div class="sp-seq">' +
      '<img class="sp-icon" src="app-icon.png" alt=""><div class="sp-name">DropLink</div>' +
      '<div class="sp-list">' + rows + '</div>' +
      (ready ? '<div class="sp-ready">' + GLYPH.done + 'Tutto pronto!</div>' : '') + '</div>' +
      (c ? '<div class="sp-veil"></div><div class="sp-card">' + svg(c[2], 'sp-card-ico') + '<div class="sp-card-title">' + c[0] +
        '</div><p>' + c[1] + '</p><button class="sp-continue" data-action="perm-continue">Continua</button></div>' : '') + '</div>';
  }

  // Ordine di iOS: rete locale prima del server (il dialog parte col primo mDNS), poi le altre.
  // Ogni dialog di sistema parte solo se il permesso non è ancora deciso, dopo la sua card.
  DL.state.boot = async function () {
    set('perm', 'running');
    if (localStorage.getItem('dl.askedLocalNetwork') !== '1') {
      await sleep(1200); // l'utente vede la sequenza di avvio prima della prima card
      await explain('network');
      localStorage.setItem('dl.askedLocalNetwork', '1'); // macOS non espone lo stato: come iOS, si ricorda il dialog
    }
    set('server', 'running');
    try { await DL.invoke('boot', { port: Number(localStorage.getItem('dl.port')) || 7878 }); } catch (e) { set('server', 'failed'); DL.flash(DL.errorText(String(e))); return; }
    // Il core non salva la config: il nome scelto nelle Impostazioni si riapplica a ogni avvio.
    if (localStorage.getItem('dl.name')) DL.invoke('set_display_name', { name: localStorage.getItem('dl.name') }).catch(() => {});
    DL.invoke('set_discoverable', { discoverable: localStorage.getItem('dl.discoverable') !== '0' }).catch(() => {});
    for (const k of ['server', 'disc', 'browse']) { set(k, 'done'); await sleep(120); }
    if (await DL.invoke('notification_permission', { request: false }) == null) {
      await explain('notifications');
      DL.invoke('notification_permission', { request: true }).catch(() => {}); // come la nativa: non aspetta la risposta
    }
    const location = () => DL.invoke('location_permission', { request: false });
    if (await location() == null && (await sleep(700), await location()) == null) { // stato vero in differita
      await explain('location');
      await DL.invoke('location_permission', { request: true });
    }
    set('perm', 'done');
    ready = true; DL.render();
    await sleep(1000);
    done = true; DL.render();
  };

  DL.mainScreen(-10, () => !done, view);
})();
