// Finestra principale: schermate di condivisione e ricezione, e la richiesta di password del remoto.
// Legge lo stato da DL.state.shareView() e DL.state.remotePrompt(); le azioni sono quelle di share.js e remote.js.
(function () {
  'use strict';

  const DL = window.DL;
  const CODE_LENGTH = 6;
  const TIPS = {
    share: [
      'Usa il QR code o il link locale nella stessa rete WiFi',
      'Il codice remoto funziona da qualsiasi rete',
      "Il file resta disponibile finché l'app è aperta",
      'Puoi proteggere il file con una password',
    ],
    receive: [
      'Usa il QR code o il link nella stessa rete WiFi',
      'Inserisci il codice remoto per ricevere da qualsiasi rete',
      'I file ricevuti vengono salvati in Download',
      'Se richiesto, inserisci la password del mittente',
    ],
  };
  const svg = (cls, body) =>
    '<svg class="' + cls + '" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">' +
    body + '</svg>';
  const ICON_DOC = svg('ms-icon', '<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/>');
  const ICON_WIFI = svg('ms-label-icon', '<path d="M2.5 9a14 14 0 0 1 19 0"/><path d="M5.5 12.5a9.5 9.5 0 0 1 13 0"/><path d="M8.5 16a5 5 0 0 1 7 0"/><circle cx="12" cy="19.5" r="0.8"/>');
  const GLOBE = '<circle cx="12" cy="12" r="9.5"/><ellipse cx="12" cy="12" rx="4.2" ry="9.5"/><path d="M12 2.5v19M2.5 12h19M4 7.5h16M4 16.5h16"/>';
  const ICON_GLOBE = svg('ms-label-icon', GLOBE);
  const ICON_WIFI_OFF = svg('ms-nonet-icon', '<path d="M2.5 9a14 14 0 0 1 19 0"/><path d="M5.5 12.5a9.5 9.5 0 0 1 13 0"/><path d="M8.5 16a5 5 0 0 1 7 0"/><circle cx="12" cy="19.5" r="0.8"/><path d="M3 3l18 18"/>');
  const ICON_NET = svg('ms-link-icon', GLOBE);
  const ICON_CHECKED = svg('ms-copy-icon', '<path d="M5 12.5l4.5 4.5L19 7.5"/>');
  let copied = null; // link copiato da meno di 1,5 s: il pulsante mostra la spunta, come CopyLinkButton
  const ICON_COPY = svg('ms-copy-icon', '<path d="M9 6.5V4.5A1.5 1.5 0 0 1 10.5 3H15l4.5 4.5v9a1.5 1.5 0 0 1-1.5 1.5h-2"/><path d="M6 7h5l4 4v9.5a1.5 1.5 0 0 1-1.5 1.5H6a1.5 1.5 0 0 1-1.5-1.5v-12A1.5 1.5 0 0 1 6 7z"/><path d="M11 7v4h4M7.5 15h4.5M7.5 18h4.5"/>');
  const ICON_DOWN = '<svg class="ms-down-icon" viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="10" fill="currentColor"/>' +
    '<path d="M12 7v9M8 12.5l4 4 4-4" fill="none" stroke="#1a1a2e" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/></svg>';
  const ICON_INFO = svg('ms-info-icon', '<circle cx="12" cy="12" r="9"/><path d="M12 11v5.5"/><path d="M12 7.8v.4"/>');

  let qrBig = false; // QR ingrandito dal tocco, come isQRExpanded
  const ICON_ZOOM = '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="10.5" cy="10.5" r="5" fill="none" stroke="#fff" stroke-width="2.4"/><path d="M14.5 14.5L19 19" stroke="#fff" stroke-width="2.6" stroke-linecap="round"/></svg>';
  let infoOpen = null; // modo ('share' | 'receive') con il popover delle info aperto
  let lastMode = null;

  function syncInfo(mode) {
    if (mode !== lastMode) {
      lastMode = mode;
      infoOpen = null;
    }
  }

  function title(text, mode) {
    const tips = infoOpen === mode
      ? '<div class="ms-tips">' + TIPS[mode].map((t) => '<div class="ms-tip"><span class="ms-bullet">•</span><span>' + DL.esc(t) + '</span></div>').join('') + '</div>'
      : '';
    return '<div class="m-title ms-head" data-k="head"><span>' + text + '</span>' +
      '<button class="ms-info" data-action="main-info" title="Suggerimenti">' + ICON_INFO + '</button>' +
      tips + '</div>';
  }

  function linkRow(icon, text) {
    const done = copied === text;
    // La chiave dopo # si copia ma non si mostra: sono 64 caratteri.
    return '<div class="ms-link">' + icon + '<span class="ms-link-text">' + DL.esc(text.split('#')[0]) + '</span>' +
      '<button class="m-copy' + (done ? ' done' : '') + '" data-action="main-copy-link" data-link="' + DL.esc(text) +
      '" title="Copia link">' + (done ? ICON_CHECKED : ICON_COPY) + '</button></div>';
  }

  // Card RETE LOCALE: QR a sinistra, testo e link con copia a destra.
  function localCard(qr, link, hint, wait) {
    return '<div class="m-card ms-card" data-k="local">' +
      '<div class="m-label">' + ICON_WIFI + 'RETE LOCALE</div>' +
      '<div class="ms-local">' +
      '<div class="ms-qr' + (qrBig ? ' big' : '') + '"' + (qr ? ' data-action="main-qr"' : '') + '>' + (qr || '<span class="ms-wait">' + DL.esc(wait) + '</span>') +
      (qr ? '<i class="ms-qr-badge">' + (qrBig ? '×' : ICON_ZOOM) + '</i>' : '') + '</div>' +
      '<div class="ms-side"><p class="ms-hint">' + DL.esc(hint) + '</p>' +
      (link ? linkRow(ICON_NET, link) : '') +
      '</div></div></div>';
  }

  // ShareCodeBoxes: caratteri Menlo bold verdi, lineetta grigia ogni tre.
  function codeChars(c) {
    return [...String(c || '')].map((ch, i, all) => DL.esc(ch) +
      ((i + 1) % 3 === 0 && i < all.length - 1 ? '<span class="ms-code-dash">–</span>' : '')).join('');
  }

  function remoteCard(r) {
    const live = r.phase === 'active';
    const head = '<div class="m-label">' + ICON_GLOBE + 'REMOTO' +
      (live ? '<span class="ms-live">Connesso</span>' : '') + '</div>';
    if (!r.code) {
      return '<div class="m-card ms-card" data-k="remote">' + head +
        '<div class="ms-status' + (r.phase === 'error' ? ' ms-error' : '') + '">' + DL.esc(DL.state.remoteStatus()) + '</div></div>';
    }
    return '<div class="m-card ms-card" data-k="remote">' + head +
      '<button class="ms-code' + (copied === r.code ? ' ms-copied' : '') + '" data-action="main-copy-link" data-link="' + DL.esc(r.code || '') + '">' +
      (copied === r.code ? ICON_CHECKED + DL.esc(T('Codice copiato!')) : codeChars(r.code)) + '</button>' +
      linkRow(ICON_NET, r.url || '') +
      (live ? '<p class="ms-note">Condividi codice o link — funziona da qualsiasi rete</p>'
        : '<div class="ms-status">' + DL.esc(DL.state.remoteStatus()) + '</div>' + DL.state.reconnectButton()) + '</div>';
  }

  // Anteprima Quick Look del file condiviso (file_thumb), caricata una volta per percorso.
  let thumb = null, thumbFor = null;
  function loadThumb(path) {
    thumbFor = path;
    if (thumb) URL.revokeObjectURL(thumb);
    thumb = null;
    DL.invoke('file_thumb', { path: path }).then((png) => {
      if (thumbFor !== path) return;
      thumb = URL.createObjectURL(new Blob([png], { type: 'image/png' }));
      DL.render();
    }).catch(() => {});
  }

  const middle = (t, max) => t.length <= max ? t : t.slice(0, max >> 1) + '…' + t.slice(t.length - (max >> 1));

  function shareView(v) {
    const s = v.share;
    const meta = s.compressing ? 'Compressione…' : (s.size > 0 ? DL.fmtBytes(s.size) : '');
    if (s.path && s.path !== thumbFor) loadThumb(s.path);
    const preview = thumb && thumbFor === s.path ? '<img class="ms-thumb" src="' + thumb + '" alt="">' : ICON_DOC;
    const net = DL.state.netScenario();
    // NoNetworkView: senza rete la schermata mostra solo il titolo e l'avviso.
    if (net === 'none') {
      return '<div class="ms-view ms-share">' + title('Condividi', 'share') +
        '<div class="ms-nonet" data-k="nonet">' + ICON_WIFI_OFF + '<b>Nessuna rete disponibile</b>' +
        '<p>Connettiti a una rete WiFi o Ethernet per condividere file</p>' +
        '<span>Verifica rete in corso...</span></div><div class="ms-spacer"></div></div>';
    }
    // APisolationInfoBanner sopra il contenuto, come lo scenario .apIsolated.
    const banner = net !== 'isolated' ? '' : '<div class="m-card ms-ap" data-k="ap">' + DL.state.ICON_WARN +
      '<div><b>Questa rete blocca la comunicazione tra dispositivi</b><small>' +
      (DL.state.netSuggestRemote() ? 'Usa la condivisione remota qui sotto: funziona anche su questa rete.'
        : 'Il QR code e il link locale potrebbero non funzionare.') + '</small></div></div>';
    return '<div class="ms-view ms-share">' + title('Condividi', 'share') + banner +
      '<div class="m-card ms-file" data-k="file">' + preview +
      '<div class="ms-file-text"><div class="ms-file-name">' + DL.esc(s.name) + '</div>' +
      '<div class="ms-file-meta">' + DL.esc(s.compressing || !s.path ? meta : middle(s.path, 47)) + '</div></div></div>' +
      localCard(s.qr, s.link, 'Chi è sulla tua stessa rete WiFi può scaricare il file tramite il QR code o il link.',
        s.compressing ? 'Compressione…' : '') +
      remoteCard(v.remote) + (DL.state.passwordRow ? DL.state.passwordRow() : '') +
      '<div class="ms-spacer"></div><div class="ms-foot" data-k="foot"><button class="ms-cancel" data-action="share-cancel">Annulla</button></div>' +
      '</div>';
  }

  // Sei caselle disegnate: tre, un trattino, tre. Il testo sta in un solo campo trasparente sopra di loro,
  // quello di remote.js; se è più lungo di un codice (un link) il campo si vede al posto delle caselle.
  function codeField() {
    const raw = DL.state.remoteInput();
    const link = raw.length > CODE_LENGTH;
    const cells = Array.from({ length: CODE_LENGTH }, (_, i) =>
      '<span class="ms-box' + (i === Math.min(raw.length, CODE_LENGTH - 1) ? ' next' : '') + '">' + DL.esc(raw[i] || '') + '</span>');
    return '<div class="ms-boxes"><input id="remote-code" class="ms-code-input' + (link ? ' link' : '') +
      '" type="text" autocomplete="off" spellcheck="false" aria-label="' + DL.esc(T('Codice o link di ricezione')) + '">' +
      cells.slice(0, 3).join('') + '<span class="ms-dash">-</span>' + cells.slice(3).join('') + '</div>';
  }

  function receiveView(v) {
    const r = v.receive;
    const ready = DL.state.remoteInput().trim() !== '';
    return '<div class="ms-view ms-share ms-recv">' + title('Ricevi', 'receive') + '<div class="ms-spacer"></div>' +
      localCard(r.qr, r.link, 'Chi è sulla tua stessa rete WiFi può inviarti file tramite il QR code o il link.', '') +
      '<div class="m-card ms-card">' +
      '<div class="m-label">' + ICON_GLOBE + 'REMOTO</div>' +
      '<p class="ms-hint">Per ricevere file da un\'altra rete, inserisci il codice a 6 cifre che vedi sull\'app del mittente.</p>' +
      '<div class="ms-sub">Codice condivisione</div>' +
      codeField() +
      (DL.state.remoteError() ? '<div class="ms-error">' + DL.esc(T(DL.state.remoteError())) + '</div>' : '') +
      '<div class="ms-go-row"><button class="m-btn ms-go" data-action="remote-download"' + (ready ? '' : ' disabled') + '>' +
      ICON_DOWN + 'Scarica</button></div>' +
      '</div>' +
      '<div class="ms-spacer"></div><div class="ms-foot"><button class="ms-cancel" data-action="receive-cancel">Annulla</button></div>' +
      '</div>';
  }

  // PasswordRequiredSheetContent di iOS. Il nome del mittente non arriva dal core: chip solo «PROTETTO».
  const ICON_LOCK = svg('ms-pass-lock', '<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>');
  function passwordView(p) {
    return '<div class="m-card ms-pass">' +
      '<div class="mr-head"><h2>Password richiesta</h2>' +
      '<button class="mr-x" data-action="remote-password-cancel" aria-label="Chiudi">' + svg('m-ico', '<path d="M7 7l10 10M17 7L7 17"/>') + '</button></div>' +
      '<div class="ms-pass-chip">' + ICON_LOCK + '<span>PROTETTO</span></div>' +
      '<p class="ms-pass-text">Il mittente ha protetto questo trasferimento. Inserisci la password per procedere.</p>' +
      '<div class="ms-pass-label">PASSWORD</div>' +
      '<div class="m-pw-field ms-pass-field">' + DL.icons.key +
      '<input id="remote-password" class="m-pw-input" type="' + (p.visible ? 'text' : 'password') + '" autocomplete="off" placeholder="••••••••">' +
      '<button class="m-icon-btn" data-action="remote-password-eye" aria-label="Mostra password">' + (p.visible ? DL.icons.eyeOff : DL.icons.eye) + '</button></div>' +
      (p.error ? '<div class="ms-error">' + DL.esc(DL.errorText(p.error)) + '</div>' : '') +
      '<button class="mr-accept" data-action="remote-password-go"' + (p.value ? '' : ' disabled') + '>Sblocca</button>' +
      '</div>';
  }

  function receiveOn() {
    const v = DL.state.shareView();
    return v.mode === 'receive' && v.receive !== null;
  }

  function shareOn() {
    const v = DL.state.shareView();
    return v.mode === 'share' && v.share !== null;
  }

  DL.mainScreen(0, () => DL.state.remotePrompt() !== null, () => passwordView(DL.state.remotePrompt()));
  DL.mainScreen(40, () => {
    const on = receiveOn();
    if (!on) DL.state.setRemoteInput(''); // uscendo dalla ricezione il codice digitato non resta
    return on;
  }, () => {
    syncInfo('receive');
    return receiveView(DL.state.shareView());
  }, 'rtl');
  DL.mainScreen(50, shareOn, () => {
    syncInfo('share');
    return shareView(DL.state.shareView());
  }, 'ltr');

  DL.action('main-qr', () => {
    qrBig = !qrBig;
    DL.render();
  });

  DL.action('main-info', () => {
    const mode = DL.state.shareView().mode;
    infoOpen = infoOpen === mode ? null : mode;
    DL.render();
  });

  DL.action('main-copy-link', async (el) => {
    try {
      const link = el.dataset.link;
      await navigator.clipboard.writeText(link);
      copied = link;
      DL.render();
      setTimeout(() => { if (copied === link) { copied = null; DL.render(); } }, 1500);
    } catch (e) {
      DL.flash('Copia non riuscita');
    }
  });
})();
