// LAN: vicini, invio con attesa, richieste in arrivo, trasferimenti e carte di esito.
// Si registra su window.DL (app.js); stato solo da eventi del core, tranne i flag locali di UI.
(function () {
  'use strict';

  const DL = window.DL;
  const DEFAULT_PEER_PORT = 7878;
  const MAX_ROWS = 6;
  const ICON_DEVICE =
    '<svg class="row-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round">' +
    '<rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4"/></svg>';

  const peers = new Map();
  const transfers = new Map();
  const sentPaths = new Map(); // nome file -> percorso locale, per Apri/Mostra dopo un invio
  let pending = [];
  let waiting = null; // { peer, ip, os, startedAt }: attesa aperta finché il core manda una fase finale
  let archive = null; // { ok, ko }: cartella da inviare in preparazione, chiusa dagli eventi di compressione
  let lastSentPeer = '';
  let expanded = false; // lista dei vicini riaperta con il campo codice pieno
  let session = null; // ultimo transfer_session_state: progresso, velocità, esito e riepilogo

  DL.state.peerCount = 0;

  // Apertura di un blocco con ingresso sfasato (classe enter, indice in --i).
  function block(i, cls) {
    return '<div class="' + cls + ' enter" style="--i:' + i + '">';
  }

  // Formati ed esiti condivisi con main-transfer.js (DL.transferFmt): stessi testi in home e in finestra.
  const MB = 1024 * 1024;
  const speedText = (bps) => (bps > 0 ? '⁦' + (bps / MB).toFixed(1) + ' MB/s⁩' : '—');
  const secs = (s) => (s < 1 ? '< 1s' : s < 60 ? Math.round(s) + 's' : DL.fmtEta(s));
  const STATUS = {
    completed: ['ok', 'Trasferimento completato', 'Consegnato'],
    partial: ['warn', 'Trasferimento parziale', 'Parziale'],
    cancelled: ['warn', 'Trasferimento annullato', 'Annullato'],
    failed: ['danger', 'Trasferimento fallito', 'Errore'],
  };
  // Testo del fallimento dal codice reason del core; l'errore grezzo non si mostra.
  const failText = (s) => DL.errorText(s.reason);
  // Il core segna la sessione ferma (stalled_secs): l'altro lato non avanza, ma la ripresa resta possibile.
  const stallText = (s) => s.stalled_secs > 0 && T(s.direction === 'receiving' ? 'In attesa del mittente…' : 'In attesa del destinatario…');
  DL.transferFmt = { speedText: speedText, secs: secs, STATUS: STATUS, failText: failText, stallText: stallText };

  function activeTransfer() {
    return [...transfers.values()].find((t) => t.state === 'active');
  }

  function settledTransfer() {
    return [...transfers.values()].find((t) => t.state !== 'active');
  }

  DL.state.lanView = () => ({ peers: [...peers.values()], active: activeTransfer(), settled: settledTransfer(),
    received: [...transfers.values()].filter((t) => t.direction === 'receiving' && t.state === 'completed'), request: pending[0], waiting, session });


  function onTransferRequest(d) {
    if (pending.some((r) => r.request_id === d.request_id)) return;
    const req = {
      request_id: d.request_id,
      sender_name: d.sender_name,
      sender_ip: d.sender_ip,
      sender_port: d.sender_port,
      files: d.files || [],
    };
    if (DL.setting('autoAccept')) {
      return void DL.downloadsDir().then((saveDir) => DL.invoke('accept_transfer', { requestId: d.request_id, saveDir })).catch(() => {});
    }
    pending.push(req);
    // Notifica di sistema come la nativa, con Accetta e Rifiuta (dl-notification in app.js).
    DL.invoke('notify', { id: d.request_id, title: T('%@ vuole inviarti dei file', d.sender_name),
      body: req.files.map((f) => f.name).join(', '), category: 'TRANSFER_REQUEST' }).catch(() => {});
  }

  async function sendTo(peerId, paths) {
    const peer = peers.get(peerId);
    if (!peer || peer.status === 'busy') return;
    if (!paths) {
      try {
        const picked = await window.__TAURI__.dialog.open({ multiple: true });
        paths = Array.isArray(picked) ? picked : picked ? [picked] : [];
      } catch (e) {
        DL.flash('Selezione non riuscita');
        return;
      }
    }
    if (paths.length === 0) return;
    try {
      const files = [];
      for (const path of paths) {
        let name = DL.baseName(path);
        const shared = await DL.invoke('share_file', { path: path, password: null }).catch(async (e) => {
          if (e !== 'is_directory') throw e;
          DL.flash('Compressione…');
          const done = new Promise((ok, ko) => { archive = { ok, ko }; });
          await DL.invoke('share_files', { paths: [path], archiveName: name, password: null });
          name += '.zip';
          return done;
        });
        sentPaths.set(name, path);
        files.push({
          name: name,
          size: shared.size ?? 0,
          mime: 'application/octet-stream',
          file_id: shared.file_id,
        });
      }
      lastSentPeer = peer.name;
      waiting = { peer: peer.name, ip: peer.ip, os: peer.os, startedAt: Date.now() };
      DL.render();
      // Da qui fasi ed esito li decide il core: evento peer_send_state.
      await DL.invoke('peer_send_start', {
        peerIp: peer.ip,
        peerPort: peer.port,
        filesJson: JSON.stringify(files),
        senderName: await DL.displayName(),
        peerName: peer.name,
      });
    } catch (e) {
      waiting = null;
      DL.flash('Invio non riuscito');
    }
  }

  async function accept(requestId) {
    const req = pending.find((r) => r.request_id === requestId);
    if (!req) return;
    pending = pending.filter((r) => r !== req);
    DL.render();
    try {
      // Il core scarica i file nella cartella; fallisce se la richiesta è scaduta.
      await DL.invoke('accept_transfer', { requestId: requestId, saveDir: await DL.downloadsDir() });
    } catch (e) {
      DL.flash('Accettazione non riuscita');
    }
  }

  async function reject(requestId) {
    pending = pending.filter((r) => r.request_id !== requestId);
    DL.render();
    try {
      await DL.invoke('reject_transfer', { requestId: requestId });
    } catch (e) {
      DL.flash('Rifiuto non riuscito');
    }
  }

  async function openPath(id, cmd) {
    const t = transfers.get(id);
    if (!t || !t.path) return;
    try {
      await DL.invoke(cmd, { path: t.path });
    } catch (e) {
      DL.flash('Apertura non riuscita');
    }
  }

  // Carta di trasferimento in corso (pannello della barra di sistema): dati dalla sessione.
  function transferCard(s, id) {
    const pct = s.total_bytes > 0 ? Math.min(100, Math.floor((s.bytes / s.total_bytes) * 100)) : 0;
    const receiving = s.direction === 'receiving';
    const gradient = receiving
      ? 'linear-gradient(90deg, #338cff, #33e680)'
      : 'linear-gradient(90deg, #59d1fa, #338cff)';
    const label = T(receiving ? 'Ricezione da %@' : 'Invio a %@', DL.esc(s.peer_name));
    return (
      block(0, 'card') +
      '<div class="t-name">' + DL.esc(s.filename) + '</div>' +
      '<div class="t-pct">' + pct + '%</div>' +
      '<div class="bar"><div class="fill" style="width:' + pct + '%;background:' + gradient + '"></div></div>' +
      '<div class="muted">' + (stallText(s) || label) + '</div>' +
      '<div class="muted">' + DL.fmtBytes(s.bytes) + ' / ' + DL.fmtBytes(s.total_bytes) + '</div>' +
      '<div class="stats">' +
      '<div class="stat"><span>Velocità</span><b>' + speedText(s.speed_bps) + '</b></div>' +
      '<div class="stat"><span>Rimanente (m:ss)</span><b>' + (s.eta_secs > 0 ? DL.fmtEta(s.eta_secs) : '—') + '</b></div>' +
      '</div>' +
      '<div class="btn-row"><button class="btn" data-action="cancel" data-id="' + DL.esc(id || '') + '">Annulla</button></div>' +
      '</div>'
    );
  }

  // Riepilogo di fine trasferimento (pannello): esito e testi come in main-transfer.js; t dà id e percorso.
  function doneCard(s, t) {
    const ok = s.outcome === 'completed';
    const id = DL.esc(t?.id || '');
    const error = s.outcome === 'failed' ? '<div class="muted">' + DL.esc(T(failText(s))) + '</div>' : '';
    const files = ok && t?.path
      ? '<div class="btn-row">' +
        '<button class="btn primary" data-action="reveal" data-id="' + id + '">Mostra</button>' +
        '<button class="btn" data-action="open" data-id="' + id + '">Apri</button>' +
        '</div>'
      : '';
    return (
      block(0, 'card') +
      '<div class="t-title">' + STATUS[s.outcome][1] + '</div>' +
      '<div class="t-name">' + DL.esc(s.filename) + '</div>' +
      error +
      files +
      '<div class="btn-row"><button class="btn" data-action="close" data-id="' + id + '">Chiudi</button></div>' +
      '</div>'
    );
  }

  function requestCard(r) {
    const total = r.files.reduce((sum, f) => sum + (Number(f.size) || 0), 0);
    const what = r.files.length === 1 ? DL.esc(r.files[0].name) : T('%lld file', r.files.length);
    const id = DL.esc(r.request_id);
    return (
      block(0, 'card') +
      '<div class="t-title">' + T('%@ vuole inviarti %@', DL.esc(r.sender_name), what) + '</div>' +
      '<div class="muted">' + DL.fmtBytes(total) + '</div>' +
      '<div class="btn-row">' +
      '<button class="btn primary" data-action="accept" data-id="' + id + '">Accetta</button>' +
      '<button class="btn" data-action="reject" data-id="' + id + '">Rifiuta</button>' +
      '</div>' +
      '</div>'
    );
  }

  function waitingCard() {
    return (
      block(0, 'card') +
      '<div class="t-title">' + (waiting.accepted ? T('Accettato, in attesa del collegamento…') : T('In attesa che %@ accetti…', DL.esc(waiting.peer))) + '</div>' +
      '<div class="btn-row"><button class="btn" data-action="cancel-wait">Annulla</button></div>' +
      '</div>'
    );
  }

  DL.screen(10, () => session?.phase === 'active', () => transferCard(session, activeTransfer()?.id));
  DL.screen(10, () => session?.phase === 'finished', () => doneCard(session, settledTransfer()));
  DL.screen(5, () => pending.length > 0, () => requestCard(pending[0]));
  DL.screen(30, () => waiting !== null, waitingCard);

  // Sezione "Vicini" della home: niente se non ci sono peer (share.js mostra i suoi bottoni).
  DL.section(30, () => {
    const list = [...peers.values()];
    if (!DL.state.codeMode) expanded = false;
    if (list.length === 0) return '';
    if (DL.state.codeMode && !expanded) {
      const label = list.length === 1 ? '1 vicino' : T('%lld vicini', list.length);
      return (
        block(0, 'card list') +
        '<button class="row collapsed" data-action="expand-peers">' +
        ICON_DEVICE +
        '<span class="row-name">' + label + '</span>' +
        '<span class="row-chev">›</span>' +
        '</button></div>'
      );
    }
    const rows = list
      .slice(0, MAX_ROWS)
      .map((p) => {
        const busy = p.status === 'busy';
        return (
          '<button class="row' + (busy ? ' busy' : '') + '" data-action="send" data-drop="peer" data-id="' + DL.esc(p.id) + '"' +
          (busy ? ' disabled' : '') + '>' +
          ICON_DEVICE +
          '<span class="row-name">' + DL.esc(p.name) + '</span>' +
          '</button>'
        );
      })
      .join('');
    return (
      '<div class="title enter" style="--i:0">Vicini</div>' +
      block(1, 'card list') + rows + '</div>'
    );
  });

  DL.action('send', (el) => sendTo(el.dataset.id));
  DL.action('expand-peers', () => {
    expanded = true;
    DL.render();
  });
  DL.action('accept', (el) => accept(el.dataset.id));
  DL.action('reject', (el) => reject(el.dataset.id));
  DL.action('cancel-wait', () => DL.invoke('peer_send_cancel'));
  // Annulla l'intera sessione, non solo il file mostrato (come iOS).
  // Chi invia e annulla chiude anche la condivisione: dopo il riepilogo si torna alla home,
  // come su Android. Il link remoto non resta acceso a metà (BUG-36).
  DL.action('cancel', async () => {
    const sending = session?.direction === 'sending';
    await DL.invoke('cancel_all_transfers').catch(() => DL.flash('Annullamento non riuscito'));
    if (sending && DL.state.shareView().mode === 'share') DL.run('share-cancel');
  });
  DL.action('close', (el) => {
    const receiving = transfers.get(el.dataset.id)?.direction === 'receiving';
    // Il riepilogo chiuso porta via tutti i trasferimenti conclusi della sessione.
    for (const [id, t] of transfers) if (t.state !== 'active') transfers.delete(id);
    session = null; // il riepilogo chiuso non torna finché il core non manda una nuova sessione
    // Fatto torna alla home, non alla schermata Ricevi o Condividi rimasta sotto.
    // La condivisione resta aperta se un altro destinatario sta ancora scaricando.
    const mode = DL.state.shareView().mode;
    if (receiving && mode === 'receive') DL.run('receive-cancel');
    else if (!receiving && mode === 'share' && !activeTransfer()) DL.run('share-cancel');
    else DL.render();
  });
  DL.action('open', (el) => openPath(el.dataset.id, 'open_file'));
  DL.action('reveal', (el) => openPath(el.dataset.id, 'reveal_in_explorer'));

  // File trascinati su un vicino: stesso invio del click sulla riga.
  DL.drop('peer', (paths, el) => sendTo(el.dataset.id, paths));

  DL.on('peer_added', (d) => {
    peers.set(d.id, {
      id: d.id,
      name: d.display_name || d.name,
      ip: d.ip,
      port: d.port || DEFAULT_PEER_PORT,
      status: d.status || 'available',
      os: d.os || '',
    });
    DL.state.peerCount = peers.size;
  });

  DL.on('peer_updated', (d) => {
    const p = peers.get(d.id);
    if (!p) return;
    if (d.status) p.status = d.status;
    if (d.display_name) p.name = d.display_name;
    DL.state.peerCount = peers.size;
  });

  DL.on('peer_removed', (d) => {
    peers.delete(d.id);
    DL.state.peerCount = peers.size;
  });

  DL.on('transfer_request', (d) => onTransferRequest(d));

  // Richiesta in arrivo scaduta: il core la toglie, qui si chiudono riga e notifica.
  DL.on('transfer_request_expired', (d) => {
    pending = pending.filter((r) => r.request_id !== d.request_id);
    DL.invoke('notify', { id: d.request_id }).catch(() => {});
  });

  // Invio a un vicino: sending, waiting e accepted tengono aperta l'attesa (accepted finché
  // il vicino non inizia a scaricare: started), le altre fasi la chiudono.
  const SEND_TEXTS = { rejected: 'Rifiutato', expired: 'Nessuna risposta' };
  DL.on('compression_completed', (d) => archive?.ok(d));
  DL.on('compression_failed', (d) => archive?.ko(d.error));

  DL.on('peer_send_state', (d) => {
    if (!waiting) return;
    if (d.phase === 'sending' || d.phase === 'waiting') return;
    if (d.phase === 'accepted') return void ((waiting.accepted = true), DL.render());
    waiting = null;
    const text = d.phase === 'failed' ? DL.errorText(d.error) : SEND_TEXTS[d.phase];
    if (text) DL.flash(text);
    else DL.render();
  });

  // Sessione intera (1 Hz mentre attiva, una volta a fine): le schermate di progresso ed esito leggono solo questa.
  DL.on('transfer_session_state', (d) => {
    session = d;
    DL.render();
  });

  DL.on('transfer_started', (d) => {
    const sending = d.direction === 'sending';
    transfers.set(d.id, {
      id: d.id,
      filename: d.filename || '',
      direction: d.direction,
      peerName: d.peer_name || (sending ? lastSentPeer : ''),
      network: d.network, // lan per i vicini e i link; p2p, relay o unknown per il codice remoto
      bytes: 0,
      total: d.total_bytes || 0,
      speed: 0,
      eta: null,
      state: 'active',
      error: null,
      path: null,
    });
  });

  DL.on('transfer_progress', (d) => {
    const t = transfers.get(d.id);
    if (!t || t.state !== 'active') return;
    t.bytes = d.bytes_transferred ?? t.bytes;
    t.total = d.total_bytes ?? t.total;
    t.speed = d.speed_bps ?? t.speed;
    t.eta = d.eta_secs ?? t.eta;
    t.network = d.network || t.network;
  });

  DL.on('transfer_completed', (d) => {
    const t = transfers.get(d.id);
    if (!t) return;
    t.state = 'completed';
    t.bytes = d.bytes_transferred ?? t.bytes;
    if (t.direction === 'receiving') {
      // Stesso nome usato in accept() per savePath.
      DL.downloadsDir()
        .then((dir) => {
          t.path = dir + '/' + String(t.filename).replaceAll('/', '');
          DL.render();
        })
        .catch(() => {});
    } else {
      t.path = sentPaths.get(t.filename) || null;
    }
  });

  DL.on('transfer_failed', (d) => {
    const t = transfers.get(d.id);
    if (!t) return;
    t.error = d.error || null;
    t.reason = d.reason;
    t.state = /^cancelled/.test(d.reason) ? 'cancelled' : 'failed';
  });
})();
