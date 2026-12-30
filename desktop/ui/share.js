(function () {
  'use strict';

  // Tentativi, tempi ed errori del link remoto li decide il core (evento remote_share_state).
  const CODE_LENGTH = 6;
  // Nome file troncato in mezzo: restano questi caratteri di inizio e di fine.
  const NAME_HEAD = 12;
  const NAME_TAIL = 8;
  const ICON_DOC =
    '<svg class="share-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round">' +
    '<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/></svg>';
  const ICON_COPY =
    '<svg class="copy-icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">' +
    '<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15V6a2 2 0 0 1 2-2h9"/></svg>';

  const invoke = DL.invoke;
  let mode = null; // null | 'share' | 'receive'
  let share = null; // { name, size, link, qr, compressing }
  let receive = null; // { link, qr }
  const OFF = { phase: 'off', attempt: 0, max_attempts: 0, code: null, url: null, error: null };
  let remote = OFF; // ultimo remote_share_state del core

  // Solo scheme://host:port: il percorso del link non serve alla UI.
  function origin(url) {
    const u = new URL(url);
    return u.protocol + '//' + u.host;
  }

  // Nome troncato al centro: inizio + «…» + fine, senza spezzare i caratteri Unicode.
  function middleName(name) {
    const chars = Array.from(name);
    if (chars.length <= NAME_HEAD + NAME_TAIL) return name;
    return chars.slice(0, NAME_HEAD).join('') + '…' + chars.slice(-NAME_TAIL).join('');
  }

  async function pick() {
    let picked;
    try {
      picked = await window.__TAURI__.dialog.open({ multiple: true });
    } catch (e) {
      DL.flash('Selezione non riuscita');
      return null;
    }
    if (!picked) return null;
    const paths = Array.isArray(picked) ? picked : [picked];
    return paths.length > 0 ? paths : null;
  }

  function goHome(message) {
    mode = null;
    share = null;
    receive = null;
    remote = OFF;
    if (message) DL.flash(message);
    else DL.render();
  }

  // Mostra la schermata di condivisione: il link locale va nel QR, poi parte il remoto.
  async function showShared(name, size, url, path) {
    const link = origin(url);
    const qr = await invoke('qr_svg', { text: link });
    share = { name: name, path: path || null, size: size, link: link, qr: qr, compressing: false };
    mode = 'share';
    DL.render();
    invoke('remote_share_start', { relayUrl: '' });
  }

  // Ferma tutte le condivisioni e il remoto (il core ignora lo stop se il remoto è spento).
  async function stopSharing() {
    await invoke('stop_all_sharing');
    await invoke('stop_remote');
  }

  // DL.state.sharePassword: impostata dalla finestra principale (interruttore "Proteggi con password").
  async function shareFiles(paths) {
    const password = DL.state.sharePassword || null;
    try {
      const single = paths.length === 1;
      const res = single && await invoke('share_file', { path: paths[0], password: password })
        .catch((e) => { if (e !== 'is_directory') throw e; });
      if (res) {
        await showShared(DL.baseName(paths[0]), res.size ?? 0, res.url, paths[0]);
        return;
      }
      // Più file o una cartella: l'archivio arriva con l'evento compression_completed.
      share = { name: single ? DL.baseName(paths[0]) : T('Archivio (%lld file)', paths.length), size: 0, link: null, qr: null, compressing: true,
        prep: { progress: 0, file: '', processed: 0, total: paths.length, startedAt: Date.now() } };
      mode = 'share';
      DL.render();
      await invoke('share_files', { paths: paths, archiveName: single ? share.name : 'DropLink_' + Date.now(), password: password });
    } catch (e) {
      await stopSharing().catch(() => {});
      goHome('Errore nella condivisione');
    }
  }

  // Anche le cadute del link attivo arrivano qui (fasi reconnecting e lost).
  DL.on('remote_share_state', (d) => {
    if (mode !== 'share') return;
    remote = d;
    if (d.renewed) DL.flash('Link rigenerato — il precedente non è più valido');
    else DL.render();
  });

  DL.on('compression_completed', async (d) => {
    if (mode !== 'share' || !share || !share.compressing) return;
    const name = share.name;
    try {
      const shared = await invoke('list_shared_files').catch(() => []);
      const found = shared.find((f) => f.id === d.file_id);
      await showShared(name, (found && found.size) || 0, d.url);
    } catch (e) {
      await stopSharing().catch(() => {});
      goHome('Errore nella condivisione');
    }
  });

  DL.on('compression_progress', (d) => {
    if (!share?.compressing) return;
    Object.assign(share.prep, { progress: d.progress, file: d.current_file, processed: d.processed, total: d.total });
    DL.renderThrottled();
  });

  // «cancelled» arriva dopo «Annulla preparazione»: come la nativa, nessun messaggio.
  DL.on('compression_failed', (d) => {
    if (mode === 'share' && share && share.compressing && d.error !== 'cancelled') goHome('Errore nella compressione');
  });

  // Stato letto dalla finestra principale (main.js): solo lettura.
  DL.state.shareView = () => ({ mode, share, receive, remote });
  DL.state.remoteStatus = () => remoteStatus();

  DL.drop('share', (paths) => {
    shareFiles(paths);
  });

  DL.action('share-pick', async () => {
    const paths = await pick();
    if (paths) shareFiles(paths);
  });

  DL.action('remote-reconnect', () => invoke('remote_reconnect'));

  DL.action('share-copy', async () => {
    if (!remote.url) return;
    try {
      await navigator.clipboard.writeText(remote.url);
      DL.flash('Link copiato');
    } catch (e) {
      DL.flash('Copia non riuscita');
    }
  });

  DL.action('share-cancel', async () => {
    try {
      if (share?.compressing) await invoke('cancel_compression').catch(() => {});
      await stopSharing();
      goHome();
    } catch (e) {
      goHome('Errore nella condivisione');
    }
  });

  DL.action('receive-start', async () => {
    try {
      const dir = await DL.downloadsDir();
      await invoke('enable_receiving', { savePath: dir, password: null });
      const st = await invoke('get_status');
      const link = 'http://' + st.local_ip + ':' + st.port;
      receive = { link: link, qr: null };
      mode = 'receive';
      DL.state.clearRemoteError();
      DL.render();
      const current = receive;
      current.qr = await invoke('qr_svg', { text: link });
      if (receive === current) DL.render();
    } catch (e) {
      goHome('Errore nella condivisione');
    }
  });

  DL.action('receive-cancel', async () => {
    try {
      await invoke('disable_receiving');
      goHome();
    } catch (e) {
      goHome('Errore nella condivisione');
    }
  });

  // Password obbligatoria e vuota: il core chiude download, caricamento e link remoto.
  let pwLocked = false;
  DL.on('share_password_state', (d) => {
    if (d.locked && !pwLocked) DL.flash('Password obbligatoria: imposta una password per condividere o ricevere in rete locale.');
    pwLocked = d.locked;
  });

  function remoteStatus() {
    switch (remote.phase) {
      case 'connecting':
        return T('Connessione (%lld/%lld)…', remote.attempt, remote.max_attempts);
      case 'preparing':
        return 'Preparazione…';
      case 'active':
        return 'Codice da inserire in remoto';
      case 'reconnecting':
        return remote.attempt ? T('Riconnessione… %lld/%lld', remote.attempt, remote.max_attempts) : 'Connessione remota persa — riconnessione…';
      case 'lost':
        return 'Connessione remota persa';
      case 'error':
        return DL.errorText(remote.error || 'connection');
      default:
        return '';
    }
  }

  function reconnectButton() {
    return remote.phase === 'lost' ? '<button class="btn" data-action="remote-reconnect">' + DL.esc(T('Riconnetti')) + '</button>' : '';
  }
  DL.state.reconnectButton = reconnectButton;

  function remoteCard() {
    const chars = remote.code ? [...remote.code] : Array(CODE_LENGTH).fill('');
    const boxes = chars.map((c) => '<span class="code-char">' + DL.esc(c) + '</span>').join('');
    return (
      '<div class="remote-card">' +
      '<div class="qr-title">REMOTO</div>' +
      '<div class="remote-row">' +
      '<div class="code-boxes">' + boxes + '</div>' +
      '<button class="copy-btn" data-action="share-copy" title="Copia link"' +
      (remote.url ? '' : ' disabled') + '>' + ICON_COPY + '</button>' +
      '</div>' +
      '<div class="remote-status">' + DL.esc(remoteStatus()) + '</div>' + reconnectButton() +
      '</div>'
    );
  }

  function qrCard(qr, placeholder) {
    return (
      '<div class="qr-card">' +
      '<div class="qr-title">RETE LOCALE</div>' +
      '<div class="qr-box' + (qr ? '' : ' empty') + '">' + (qr ? qr : '<div class="muted">' + DL.esc(placeholder) + '</div>') + '</div>' +
      '</div>'
    );
  }

  function shareView() {
    const s = share;
    const size = s.size > 0 ? DL.fmtBytes(s.size) : '';
    return (
      '<div class="share-head">' + ICON_DOC +
      '<span class="share-name">' + DL.esc(middleName(s.name)) + '</span>' +
      '<span class="share-size">' + DL.esc(size) + '</span></div>' +
      qrCard(s.qr, s.compressing ? 'Compressione…' : '') +
      remoteCard() +
      '<div class="btn-row"><button class="btn" data-action="share-cancel">Annulla</button></div>'
    );
  }

  function receiveView() {
    return (
      qrCard(receive.qr, '') +
      '<div class="share-hint">Chi è sulla tua rete può inviarti file con il QR code.</div>' +
      '<div class="btn-row"><button class="btn" data-action="receive-cancel">Annulla</button></div>'
    );
  }

  DL.screen(40, () => mode === 'receive' && receive !== null, receiveView);
  DL.screen(50, () => mode === 'share' && share !== null, shareView);

  // Sezione home: zona di trascinamento e pulsanti, solo senza dispositivi vicini.
  DL.section(20, () => {
    if (DL.state.codeMode) return '';
    const zone =
      '<button class="drop-zone" data-drop="share" data-action="share-pick">' +
      '<span class="drop-label">Trascina qui un file</span>' +
      '<span class="drop-sub">o fai clic per sceglierlo</span></button>';
    const noPeers = (DL.state.peerCount || 0) === 0;
    const pills = noPeers
      ? '<div class="pills">' +
        '<button class="btn primary" data-action="share-pick">Condividi</button>' +
        '<button class="btn" data-action="receive-start">Ricevi</button>' +
        '</div>'
      : '';
    return '<div class="share-section">' + zone + pills + '</div>';
  });
})();
