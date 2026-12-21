// Finestra principale: viste dei trasferimenti (invio, ricezione, esito, richiesta, attesa, preparazione).
// Progresso, velocità, ETA, N/M, durata ed esito vengono da transfer_session_state (DL.state.lanView().session);
// formati ed esiti da DL.transferFmt (lan.js); le azioni e gli id sono quelli di lan.js e share.js.
(function () {
  'use strict';

  const DL = window.DL;

  // Icone in tratto, al posto degli SF Symbols di TransferProgressView, TransferStatCards,
  // TransferCompletedView, CompressionView e TransferRequestView.
  const svg = (cls, body) =>
    '<svg class="' + cls + '" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">' +
    body + '</svg>';
  const CIRCLE = '<circle cx="12" cy="12" r="9"/>';
  const ICON = {
    laptop: '<path d="M5 6a1 1 0 0 1 1-1h12a1 1 0 0 1 1 1v9H5z"/><path d="M2.5 18.5h19"/>', // laptopcomputer
    doc: '<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/>', // doc
    open: '<path d="M14 4h6v6M20 4l-9 9"/><path d="M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5"/>', // arrow.up.forward.app
    folder: '<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',
    err: CIRCLE + '<path d="M9 9l6 6M15 9l-6 6"/>', // xmark.circle
  };

  const lan = () => DL.state.lanView();
  const netName = (s) => (s.network === 'lan' ? 'Rete locale' : 'Remoto');
  const speedText = (bps) => DL.transferFmt.speedText(bps);
  const secs = (s) => DL.transferFmt.secs(s);

  // TransferProgressView di iOS: card con anello e statistiche, card del peer, card del file, Annulla.
  // eta_secs 0 vuol dire ignoto. L'id del trasferimento serve solo ad Annulla.
  function progressView(s, id) {
    const known = s.total_bytes > 0;
    const pct = known ? Math.min(100, Math.floor((s.bytes / s.total_bytes) * 100)) : 0;
    const receiving = s.direction === 'receiving';
    const bytes = known ? DL.fmtBytes(s.bytes) + ' / ' + DL.fmtBytes(s.total_bytes) : DL.fmtBytes(s.bytes);
    const cell = (k, v) => '<div><span>' + k + '</span><b>' + v + '</b></div>';
    return (
      '<div class="mp' + (receiving ? ' mp-recv' : '') + '">' +
      '<div class="mp-card mp-main">' +
      '<div class="mp-head"><i class="mp-dot"></i><span>' + (DL.transferFmt.stallText(s) || (receiving ? 'RICEZIONE IN CORSO' : 'INVIO IN CORSO')) + '</span><em>TLS ✓</em></div>' +
      // Gradiente nel colore della direzione (vedi --mp-a/--mp-b in main-transfer.css): con l'svg
      // ruotato di -90° gli estremi si ruotano anche loro.
      '<div class="mp-ring"><svg viewBox="0 0 150 150" aria-hidden="true">' +
      '<defs><linearGradient id="mp-grad" x1="1" y1="0" x2="0" y2="1"><stop offset="0" class="mp-a"/><stop offset="1" class="mp-b"/></linearGradient></defs>' +
      '<circle class="mp-track" cx="75" cy="75" r="70"/>' +
      (pct > 0 ? '<circle class="mp-arc" cx="75" cy="75" r="70" pathLength="100" stroke-dasharray="' + pct + ' 100"/>' : '') +
      '</svg><div class="mp-num"><b>' + (known ? pct : '—') + (known ? '<small>%</small>' : '') + '</b><span>' + bytes + '</span></div></div>' +
      '<div class="mp-stats">' + cell('VELOCITÀ', speedText(s.speed_bps)) + cell('RIMANENTE', s.eta_secs > 0 ? DL.fmtEta(s.eta_secs) : '—') + '</div>' +
      '</div>' +
      '<div class="mp-card mp-peer"><span class="mp-ico">' + svg('m-ico', ICON.laptop) + '</span>' +
      '<div><b>' + DL.esc(s.peer_name || (receiving ? 'Mittente' : 'Destinatario')) + '</b><span>' + netName(s) + '</span></div>' +
      '<em>' + (receiving ? 'INVIA' : 'RICEVE') + '</em></div>' +
      '<div class="mp-card mp-file">' + svg('m-ico', ICON.doc) + '<span class="mp-name">' + DL.esc(s.filename) + '</span>' +
      '<span class="mp-size">' + T('%lld di %lld', s.files_done, s.files_total) + '</span></div>' +
      '<button class="mp-cancel" data-action="cancel" data-id="' + DL.esc(id || '') + '">' +
      svg('m-ico', '<path d="M7 7l10 10M17 7L7 17"/>') + 'Annulla trasferimento</button>' +
      '</div>'
    );
  }

  // Fine trasferimento come su iPhone: TransferCompletedView (completato, parziale, annullato) e TransferFailedView
  // (errore). Il colore dice l'esito; il pulsante Fatto resta nel colore della direzione.
  // Esito e testi da transfer_session_state.outcome (DL.transferFmt.STATUS).
  // Chi ha annullato, dal reason del core: «Destinatario · Annullato» sembrava opera del destinatario.
  const CANCEL_VERB = { cancelled_by_user: 'Annullato da te', cancelled_by_receiver: 'Annullato dal destinatario', cancelled_by_sender: 'Annullato dal mittente' };
  const X = '<path d="M7 7l10 10M17 7L7 17"/>', CHECK = '<path d="M5 12.5l4.5 4.5L19 7.5"/>';
  const cell = (k, v) => '<div><span>' + k + '</span><b>' + v + '</b></div>';

  // t è la voce per file del trasferimento chiuso (id e percorso per Apri/Mostra).
  // files: i file ricevuti della sessione, una riga ciascuno.
  function settledView(s, t, files) {
    const [tone, title, verb] = DL.transferFmt.STATUS[s.outcome];
    const id = DL.esc(t?.id || ''), receiving = s.direction === 'receiving';
    const bytes = s.outcome === 'completed' ? s.total_bytes || s.bytes : s.bytes;
    const hero = (sub) => '<div class="mp-card mf-hero"><span class="mf-halo">' + svg('m-ico', s.outcome === 'completed' ? CHECK : X) +
      '</span><h2>' + title + '</h2><p>' + sub + '</p></div>';
    let body;
    if (s.outcome === 'failed') {
      body = hero(DL.esc(T(DL.transferFmt.failText(s)))) +
        '<div class="mp-card mf-meta"><div class="mf-section">' + svg('m-ico', CIRCLE + '<path d="M12 11v5M12 8v.2"/>') + 'DETTAGLI ERRORE</div>' +
        (s.total_bytes > 0 ? cell('AL', Math.floor((s.bytes / s.total_bytes) * 100) + '% · ' + DL.fmtBytes(s.bytes) + ' / ' + DL.fmtBytes(s.total_bytes)) : '') +
        (s.peer_name ? cell('DEVICE', DL.esc(s.peer_name)) : '') + '</div>';
    } else {
      // Con 0 file consegnati (annullato) i byte sono scartati: niente «consegnati».
      const sub = s.outcome === 'partial' || s.files_done === 0
        ? T('%lld di %lld file trasferiti', s.files_done, s.files_total)
        : s.elapsed_secs > 0
          ? T('%@ · %@ consegnati in %@', T('%lld file', s.files_done), DL.fmtBytes(bytes), secs(s.elapsed_secs))
          : T('%@ · %@ consegnati', T('%lld file', s.files_done), DL.fmtBytes(bytes));
      body = hero(sub) +
        '<div class="mp-stats mf-stats">' + cell('FILE', T('%lld di %lld', s.files_done, s.files_total)) +
        cell('VELOCITÀ', speedText(s.avg_speed_bps)) + cell('TEMPO', secs(s.elapsed_secs)) + '</div>' +
        '<div class="mp-card mp-peer"><span class="mp-ico">' + svg('m-ico', ICON.laptop) + '</span>' +
        '<div><b>' + DL.esc(s.peer_name || (receiving ? 'Mittente' : 'Destinatario')) + '</b><span>' + T((s.outcome === 'cancelled' && CANCEL_VERB[s.reason]) || verb) + '</span></div>' +
        (s.outcome === 'completed' ? svg('m-ico mf-check', CHECK) : '<em>' + (s.network === 'lan' ? 'LAN' : 'WAN') + '</em>') + '</div>' +
        (s.outcome === 'completed' && receiving && files.length
          ? '<div class="mp-card mf-files"><div class="mf-section">' + svg('m-ico', ICON.doc) + 'FILE RICEVUTI</div>' +
            files.map((f) => {
              const fid = DL.esc(f.id);
              return '<div class="mf-file">' + svg('m-ico', ICON.doc) + '<div><b>' + DL.esc(f.filename) + '</b><span>' + DL.fmtBytes(f.total || f.bytes) + '</span></div>' +
                '<button class="mf-open" data-action="open" data-id="' + fid + '">' + svg('m-ico', ICON.open) + 'Apri</button>' +
                '<button class="mf-reveal" data-action="reveal" data-id="' + fid + '" aria-label="Mostra nel Finder">' + svg('m-ico', ICON.folder) + '</button></div>';
            }).join('') + '</div>'
          : '');
    }
    return '<div class="mp mf mf-' + tone + (receiving ? ' mf-recv' : '') + '">' + body +
      '<button class="mf-done" data-action="close" data-id="' + id + '">' + svg('m-ico', CHECK) + 'Fatto</button></div>';
  }

  // Sheet dal basso come su iPhone (TransferRequestView, WaitingAcceptView): fondale e pannello.
  const sheet = (cls, body) =>
    '<div class="m-sheet"><div class="m-scrim" data-k="scrim" data-fx="fade"></div>' +
    '<div class="m-sheet-panel ' + cls + '" data-k="panel" data-fx="bottom"><div class="m-grabber"></div>' + body + '</div></div>';
  const ext = (n) => (/\.([^.]+)$/.exec(n) || [])[1]?.toUpperCase();

  function requestView(r) {
    const id = DL.esc(r.request_id);
    const total = r.files.reduce((a, f) => a + (f.size || 0), 0);
    const types = [...new Set(r.files.map((f) => ext(f.name)).filter(Boolean))].sort().join(', ') || '—';
    const row = (k, v, cls) => '<div><span>' + k + '</span><b' + (cls ? ' class="' + cls + '"' : '') + '>' + v + '</b></div>';
    return sheet('mr',
      '<div class="mr-head"><h2>Richiesta trasferimento</h2>' +
      '<button class="mr-x" data-action="reject" data-id="' + id + '" aria-label="Chiudi">' + svg('m-ico', '<path d="M7 7l10 10M17 7L7 17"/>') + '</button></div>' +
      '<div class="mr-peer"><span class="mr-ico">' + svg('m-ico', ICON.laptop) + '</span>' +
      '<div><b>' + DL.esc(r.sender_name) + '</b><span>' + T('vuole inviarti %lld file', r.files.length) + '</span></div></div>' +
      '<div class="mr-meta">' + row('DIMENSIONE', DL.fmtBytes(total)) + row('TIPI', DL.esc(types)) +
      row('CIFRATURA', 'TLS 1.3 ✓', 'mr-ok') + '</div>' + // il core trasferisce su TLS/QUIC (rustls)
      '<div class="mr-actions"><button class="mr-reject" data-action="reject" data-id="' + id + '">Rifiuta</button>' +
      '<button class="mr-accept" data-action="accept" data-id="' + id + '">Accetta</button></div>');
  }

  // Tempo trascorso dell'attesa: aggiornato ogni secondo senza ridisegnare. La scadenza la decide il core.
  function elapsed(w) {
    const s = Math.max(0, Math.floor((Date.now() - w.startedAt) / 1000));
    return [String(Math.floor(s / 60)).padStart(2, '0') + ':' + String(s % 60).padStart(2, '0'), 'In attesa della risposta del destinatario…'];
  }
  setInterval(() => {
    const w = lan().waiting, el = document.querySelector('.mw-elapsed');
    if (w && el) el.textContent = elapsed(w)[0];
  }, 1000);

  function waitingView(w) {
    const [time, hint] = elapsed(w);
    const os = { macos: 'Mac', ios: 'iPhone', android: 'Android', windows: 'Windows', linux: 'Linux' }[w.os] || '';
    return sheet('mw',
      '<h2 class="mw-title">' + (w.accepted ? 'Accettato, in attesa del collegamento…' : 'In attesa di accettazione…') + '</h2>' +
      '<div class="mw-rings"><i></i><i></i><i></i><span class="mw-core">' + svg('m-ico', ICON.laptop) + '</span></div>' +
      '<div class="mw-peer"><b>' + DL.esc(w.peer) + '</b><span>' + [w.ip, os].filter(Boolean).map(DL.esc).join(' · ') + '</span></div>' +
      '<div class="mw-timer"><b class="mw-elapsed">' + time + '</b><span>' + hint + '</span></div>' +
      '<button class="mw-cancel" data-action="cancel-wait">Annulla</button>');
  }

  // Preparazione dell'archivio per il link: la stessa forma di progressView, ma al posto di velocità e
  // destinatario dice cosa sta facendo (file in lavorazione, quanti ne mancano, tempo stimato).
  function prepView(s) {
    const p = s.prep, pct = Math.min(100, Math.floor(p.progress * 100));
    const elapsed = (Date.now() - p.startedAt) / 1000;
    const eta = p.progress > 0.05 ? (elapsed / p.progress) * (1 - p.progress) : null; // stima solo dopo un avvio stabile
    const done = p.progress >= 1;
    return (
      '<div class="mp mp-prep">' +
      '<div class="mp-card mp-main">' +
      '<div class="mp-head"><i class="mp-dot"></i><span>' + (done ? 'ARCHIVIO PRONTO' : 'PREPARAZIONE ARCHIVIO') + '</span><em>ZIP</em></div>' +
      '<div class="mp-ring"><svg viewBox="0 0 150 150" aria-hidden="true">' +
      '<defs><linearGradient id="mp-grad" x1="1" y1="0" x2="0" y2="1"><stop offset="0" class="mp-a"/><stop offset="1" class="mp-b"/></linearGradient></defs>' +
      '<circle class="mp-track" cx="75" cy="75" r="70"/>' +
      (pct > 0 ? '<circle class="mp-arc" cx="75" cy="75" r="70" pathLength="100" stroke-dasharray="' + pct + ' 100"/>' : '') +
      '</svg><div class="mp-num"><b>' + pct + '<small>%</small></b><span>' + T('%lld / %lld file', p.processed, p.total) + '</span></div></div>' +
      '<div class="mp-stats">' + cell('FILE PRONTI', T('%lld di %lld', p.processed, p.total)) +
      cell('RIMANENTE', done ? '—' : eta == null ? 'Stima…' : '~' + secs(eta)) + '</div>' +
      '</div>' +
      '<div class="mp-card mp-peer"><span class="mp-ico">' + svg('m-ico', ICON.doc) + '</span>' +
      '<div><b>' + DL.esc(p.file ? DL.baseName(p.file) : 'Lettura dei file…') + '</b>' +
      '<span>' + (done ? 'Registrazione del link…' : p.file ? 'In compressione' : 'Avvio') + '</span></div>' +
      '<em>' + (done ? 'FATTO' : 'IN CORSO') + '</em></div>' +
      '<div class="mp-card mp-file">' + svg('m-ico', ICON.folder) + '<span class="mp-name">' + DL.esc(s.name) + '.zip</span>' +
      '<span class="mp-size">per il link</span></div>' +
      '<button class="mp-cancel" data-action="share-cancel">' + svg('m-ico', X) + 'Annulla preparazione</button>' +
      '</div>'
    );
  }

  DL.mainScreen(10, () => lan().session?.phase === 'active', () => progressView(lan().session, lan().active?.id), 'bottom');
  DL.mainScreen(10, () => lan().session?.phase === 'finished', () => settledView(lan().session, lan().settled, lan().received), 'bottom');
  DL.mainScreen(5, () => !!lan().request, () => requestView(lan().request), 'sheet');
  DL.mainScreen(30, () => !!lan().waiting, () => waitingView(lan().waiting), 'sheet');
  DL.mainScreen(45, () => !!DL.state.shareView().share?.compressing, () => prepView(DL.state.shareView().share), 'bottom');
})();
