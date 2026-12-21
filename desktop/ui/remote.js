// Ricezione remota: campo codice o link (sezione 10) e schermata password (schermata 0).
// Porta MenuBarCodeField, passwordView di MenuBarPanelView e il flusso
// di ContentViewModel+RemoteReceive. Progresso ed esito li disegna lan.js dagli eventi.
(function () {
  'use strict';

  const CODE_ID = 'remote-code';
  const PASSWORD_ID = 'remote-password';

  let raw = ''; // testo del campo, così com'è: codice o link li legge il core
  let codeError = null; // errore dell'ultimo tentativo, sotto il campo
  let busy = false;
  let prompt = null; // { value, error }: schermata password
  let failedCount = 0; // file falliti dell'ultimo download, per «Riprova»
  let focusId = null; // campo da rimettere a fuoco dopo ogni render
  let caret = null; // { id, start, end }

  const content = document.getElementById('content');
  DL.state.codeMode = false;

  function saveCaret(el) {
    caret = { id: el.id, start: el.selectionStart, end: el.selectionEnd };
  }

  function setRaw(text) {
    raw = text;
    DL.state.codeMode = raw.length > 0;
    const el = document.getElementById(CODE_ID);
    if (el && el.value !== raw) el.value = raw;
  }

  function onCodeInput(el) {
    const was = DL.state.codeMode, err = codeError;
    setRaw(el.value);
    codeError = null;
    saveCaret(el);
    // Il pannello cambia solo con il campo pieno o vuoto, la principale disegna ogni carattere.
    if (DL.state.main || err || was !== DL.state.codeMode) DL.render();
  }

  // Incolla: legge gli appunti e li tratta come testo digitato.
  async function pasteFromClipboard() {
    let text;
    try {
      text = await DL.invoke('plugin:clipboard-manager|read_text');
    } catch (_) {
      return;
    }
    const el = document.getElementById(CODE_ID);
    if (!el || typeof text !== 'string') return;
    el.value = text;
    focusId = CODE_ID;
    el.focus();
    onCodeInput(el);
  }

  // Dopo ogni render (anche quelli di lan.js) ripristina valore, fuoco e selezione.
  new MutationObserver(() => {
    const codeEl = document.getElementById(CODE_ID);
    const pwEl = document.getElementById(PASSWORD_ID);
    if (codeEl) codeEl.value = raw;
    if (pwEl) pwEl.value = prompt ? prompt.value : '';
    if (focusId === null) return;
    const el = document.getElementById(focusId);
    if (!el) {
      focusId = null;
      return;
    }
    if (el !== document.activeElement) {
      el.focus();
      if (caret && caret.id === focusId) el.setSelectionRange(caret.start, caret.end);
    }
  }).observe(content, { childList: true, subtree: true });

  document.addEventListener('selectionchange', () => {
    const el = document.activeElement;
    if (el && (el.id === CODE_ID || el.id === PASSWORD_ID)) saveCaret(el);
  });
  document.addEventListener('focusin', (e) => {
    if (e.target.id === CODE_ID || e.target.id === PASSWORD_ID) focusId = e.target.id;
  });
  document.addEventListener('focusout', (e) => {
    // Un nodo ancora connesso perde il fuoco per scelta dell'utente; un nodo rimosso dal render no.
    if (e.target.id === CODE_ID || e.target.id === PASSWORD_ID) setTimeout(() => { if (e.target.isConnected) focusId = null; });
  });
  document.addEventListener('input', (e) => {
    if (e.target.id === CODE_ID) onCodeInput(e.target);
    else if (e.target.id === PASSWORD_ID && prompt) {
      const was = !!prompt.value, err = prompt.error;
      prompt.value = e.target.value;
      prompt.error = null; // «Password errata.» sparisce alla prima battuta
      if (err || was !== !!prompt.value) DL.render(); // abilita o spegne «Sblocca»
    }
  });
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && prompt) return cancelPrompt();
    if (e.key !== 'Enter') return;
    if (e.target.id === CODE_ID) startFromCode();
    else if (e.target.id === PASSWORD_ID) submitPassword();
  });

  DL.state.remotePrompt = () => prompt;
  DL.state.remoteError = () => (busy ? 'Risoluzione link…' : codeError);
  DL.state.clearRemoteError = () => { if (!busy) codeError = null; }; // Ricevi riaperto: niente errore del codice precedente
  DL.state.remoteInput = () => raw;
  DL.state.setRemoteInput = setRaw;

  function startFromCode() {
    if (busy || !raw.trim()) return;
    const input = raw;
    setRaw('');
    codeError = null;
    notified = 0;
    start(input);
  }

  function submitPassword() {
    if (busy || !prompt || prompt.value === '') return;
    const password = prompt.value;
    prompt.value = '';
    prompt.error = null;
    DL.invoke('remote_receive_password', { password });
  }

  async function start(input) {
    busy = true;
    DL.render();
    DL.invoke('remote_receive_start', { relayUrl: '', input, savePath: await DL.downloadsDir() });
  }

  // Fasi, tentativi ed errori li decide il core (evento remote_receive_state).
  let notified = 0; // ricevuti già notificati nella sessione
  DL.on('remote_receive_state', (d) => {
    busy = d.phase === 'resolving';
    failedCount = d.phase === 'done' ? d.failed.length : 0;
    if (d.phase === 'password') {
      if (!prompt) focusId = PASSWORD_ID;
      prompt = { value: prompt ? prompt.value : '', visible: prompt ? prompt.visible : false, error: d.error === 'wrong_password' ? d.error : null };
    } else if (d.phase !== 'resolving') {
      prompt = null;
    }
    if (d.phase === 'resolving' && notified === 0) codeError = null;
    if (d.phase === 'error') codeError = DL.errorText(d.error);
    if (d.phase === 'done') {
      for (const f of d.received.slice(notified)) { // come la nativa: una notifica per ogni file ricevuto
        DL.invoke('notify', { id: f.path, title: T('File Ricevuto'), body: f.name, category: 'FILE_RECEIVED' }).catch(() => {});
      }
      notified = d.received.length;
      codeError = failedCount ? 'Download non riuscito' : null;
    }
    if (d.phase === 'off' || d.phase === 'error') notified = 0;
    DL.render();
  });

  DL.action('remote-download', () => startFromCode());
  DL.action('remote-paste', () => pasteFromClipboard());
  DL.action('remote-password-go', () => submitPassword());
  function cancelPrompt() {
    prompt = null;
    focusId = null;
    DL.invoke('remote_receive_cancel');
    DL.render();
  }
  DL.action('remote-password-cancel', cancelPrompt);
  DL.action('remote-password-eye', () => {
    prompt.visible = !prompt.visible;
    focusId = PASSWORD_ID;
    DL.render();
  });
  DL.action('remote-retry', () => DL.invoke('remote_receive_retry'));

  // Sezione 10 della home: campo codice o link.
  DL.section(10, () => {
    const filled = raw.length > 0;
    return (
      '<div class="remote">' +
      '<div class="remote-field' + (filled ? ' filled' : '') + '">' +
      '<input id="' + CODE_ID + '" class="remote-input" type="text" autocomplete="off" spellcheck="false"' +
      ' placeholder="Codice o link di ricezione">' +
      (filled ? '<button class="btn primary remote-go" data-action="remote-download">Scarica</button>'
        : '<button class="btn remote-paste" data-action="remote-paste">Incolla</button>') +
      '</div>' +
      (busy ? '<div class="muted remote-line">Risoluzione link…</div>' : '') +
      (codeError ? '<div class="remote-error">' + DL.esc(codeError) + '</div>' : '') +
      (failedCount ? '<button class="btn" data-action="remote-retry">' + DL.esc(T('Riprova')) + '</button>' : '') +
      '</div>'
    );
  });

  // Schermata 0: password richiesta dal core.
  DL.screen(0, () => prompt !== null, () =>
    '<div class="card">' +
    '<div class="t-title">Password richiesta</div>' +
    '<div class="remote-field' + (prompt.value ? ' filled' : '') + '">' +
    '<input id="' + PASSWORD_ID + '" class="remote-input" type="password" autocomplete="off" placeholder="Password...">' +
    '</div>' +
    (prompt.error ? '<div class="remote-error">' + DL.esc(prompt.error) + '</div>' : '') +
    '<div class="btn-row">' +
    '<button class="btn primary" data-action="remote-password-go">Scarica</button>' +
    '<button class="btn" data-action="remote-password-cancel">Annulla</button>' +
    '</div>' +
    '</div>'
  );
})();
