// Finestra principale, schermata home: logo, rete, zona di condivisione, password, vicini e ricevi.
(function () {
  'use strict';

  const NET_REFRESH_MS = 5000;
  const net = { ssid: null, at: 0 }; // ssid cache, aggiornato al massimo ogni 5 s
  let pwOn = false, pwVisible = false, pwWanted = false, pwCaret = null;

  const svg = (body) =>
    '<svg class="m-ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" ' +
    'stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' + body + '</svg>';
  const ICON_WIFI = svg('<path d="M5 12.5a10 10 0 0 1 14 0"/><path d="M8.5 16a5 5 0 0 1 7 0"/><path d="M12 19.5h.01"/>');
  const ICON_TRAY = svg('<path d="M12 3v11"/><path d="M8 10l4 4 4-4"/><path d="M8.5 7H6a1.5 1.5 0 0 0-1.5 1.5v11A1.5 1.5 0 0 0 6 21h12a1.5 1.5 0 0 0 1.5-1.5v-11A1.5 1.5 0 0 0 18 7h-2.5"/>');
  // key.fill: chiave piena, come l'SF Symbol della nativa.
  // gearshape: ingranaggio a otto denti, come l'SF Symbol.
  const ICON_GEAR = svg('<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/>');
  const ICON_KEY = '<svg class="m-ico" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">' +
    '<path fill-rule="evenodd" d="M12 1.5a5.5 5.5 0 0 1 1.75 10.71V14h2.5v2.5h-2.5v1.5h2v2.5h-2l-1.75 1.75-1.75-1.75v-8.29A5.5 5.5 0 0 1 12 1.5zm0 2.75a1.75 1.75 0 1 0 0 3.5 1.75 1.75 0 0 0 0-3.5z"/></svg>';
  // eye.fill: occhio pieno con la pupilla scavata
  const ICON_EYE = '<svg class="m-ico" viewBox="0 0 24 24" aria-hidden="true"><path fill="currentColor" fill-rule="evenodd" ' +
    'd="M12 5C5.5 5 2 12 2 12s3.5 7 10 7 10-7 10-7-3.5-7-10-7zm0 3.2a3.8 3.8 0 1 1 0 7.6 3.8 3.8 0 0 1 0-7.6z"/>' +
    '<circle cx="12" cy="12" r="1.9" fill="currentColor"/></svg>';
  const ICON_EYE_OFF = svg('<path d="M3 3l18 18"/><path d="M10.6 5.1A10 10 0 0 1 12 5c6.5 0 10 7 10 7a17 17 0 0 1-3.2 4.1"/><path d="M6.6 6.6A17 17 0 0 0 2 12s3.5 7 10 7a9.8 9.8 0 0 0 5.4-1.6"/>');
  DL.icons = { key: ICON_KEY, eye: ICON_EYE, eyeOff: ICON_EYE_OFF };
  const ICON_CHECK = svg('<path d="M5 12.5l4.5 4.5L19 7.5"/>');
  // SF Symbol per sistema, come DiscoveredDevice.symbolName: desktopcomputer, pc, terminal, iphone.
  const fillIco = (body) => '<svg class="m-ico" viewBox="0 0 24 24" aria-hidden="true">' + body + '</svg>';
  const ICON_OS = {
    mac: fillIco('<rect x="2.5" y="3.5" width="19" height="13" rx="2" fill="currentColor"/><rect x="4" y="5" width="16" height="9" rx="0.8" fill="rgba(0,0,0,.35)"/><path d="M10 16.5h4v2.5h2.5v1.5h-9V19H10z" fill="currentColor"/>'),
    windows: svg('<rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4"/>'),
    linux: svg('<rect x="3" y="4" width="18" height="16" rx="2.5"/><path d="M7 9l3 3-3 3M12 15h5"/>'),
    ios: svg('<rect x="6.5" y="2.5" width="11" height="19" rx="2.5"/><path d="M11 5h2"/>'),
    android: svg('<rect x="6.5" y="2.5" width="11" height="19" rx="2"/><path d="M10.5 18.5h3"/>'),
  };
  const OS_LABEL = { mac: 'Mac', windows: 'Windows', linux: 'Linux', ios: 'Ios', android: 'Android' }; // os.capitalized
  const deviceIcon = (os) => ICON_OS[os] || ICON_OS.mac;
  const ICON_DOWNLOAD = '<svg class="m-ico" viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="10" fill="currentColor"/>' +
    '<path d="M12 7v9M8 12.5l4 4 4-4" fill="none" stroke="#1a1a2e" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/></svg>';
  // "network" degli SF Symbols: un globo.
  const ICON_NETWORK = svg('<circle cx="12" cy="12" r="9.5"/><ellipse cx="12" cy="12" rx="4.2" ry="9.5"/><path d="M12 2.5v19M2.5 12h19M4 7.5h16M4 16.5h16"/>');
  const ICON_ANTENNA = svg('<circle cx="12" cy="12" r="1.5"/><path d="M8.5 8.5a5 5 0 0 0 0 7M15.5 8.5a5 5 0 0 1 0 7M5.6 5.6a9 9 0 0 0 0 12.8M18.4 5.6a9 9 0 0 1 0 12.8"/>');
  let devOpen = false; // come ShareHomeView: Vicini chiusi all'apertura
  const ICON_CHEVRON_UP = svg('<path d="M3.5 16l8.5-8.5 8.5 8.5"/>').replace('class="m-ico"', 'class="m-ico m-chev"');
  // paperplane.fill
  const ICON_PLANE = fillIco('<path d="M21.5 2.5L2.8 10.2c-.6.3-.6 1.1 0 1.3l6.4 2.6 2.6 6.4c.3.6 1.1.6 1.3 0z" fill="currentColor"/><path d="M9.2 14.1L21.5 2.5" stroke="rgba(0,0,0,.35)" stroke-width="1.2"/>').replace('class="m-ico"', 'class="m-ico m-trail"');
  const ICON_CLOCK = svg('<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>').replace('class="m-ico"', 'class="m-ico m-trail"');
  const LOGO = '<img class="m-logo" src="logo.svg" alt="">'; // stesso SVG di LogoStilizzato della nativa

  // Aggiorna il nome della rete; il render arriva solo se l'ssid cambia.
  function refreshNetwork() {
    if (Date.now() - net.at < NET_REFRESH_MS) return;
    net.at = Date.now();
    // Il nome Wi-Fi arriva dalla shell (CoreWLAN, serve il permesso di posizione); il core è il ripiego.
    Promise.all([DL.invoke('wifi_ssid').catch(() => null), DL.invoke('get_network_info').catch(() => null)]).then(([wifi, st]) => {
      const ssid = wifi || (st && st.ssid ? String(st.ssid) : null);
      if (ssid !== net.ssid) { net.ssid = ssid; DL.render(); }
    }).catch(() => {});
  }

  // Scenario di rete come ContentViewModel.shareNetworkScenario: rete e internet dallo snapshot del core,
  // isolamento AP solo dall'evento ap_isolation_changed e solo con confidence high/medium.
  const link = { up: true, internet: true, isolated: false, suggestRemote: false };
  DL.on('network_snapshot_changed', (s) => {
    if (s.internet_reachable !== 'unknown') link.internet = s.internet_reachable === 'yes';
    link.up = s.connection_type !== 'none';
  });
  DL.on('ap_isolation_changed', (d) => {
    link.isolated = d.status === 'isolated' && d.confidence !== 'low';
    link.suggestRemote = !!d.suggest_remote;
  });
  DL.state.netScenario = () => !link.up || (link.isolated && !link.internet) ? 'none' : link.isolated ? 'isolated' : 'ok';
  DL.state.netSuggestRemote = () => link.suggestRemote;
  const ICON_WARN = '<svg class="m-ico m-warn" viewBox="0 0 24 24" aria-hidden="true"><path fill="currentColor" fill-rule="evenodd" ' +
    'd="M10.3 3.2a2 2 0 0 1 3.4 0l8.4 14.6A2 2 0 0 1 20.4 21H3.6a2 2 0 0 1-1.7-3.2zM12 8.5a1.2 1.2 0 0 0-1.2 1.3l.4 4.7a.8.8 0 0 0 1.6 0l.4-4.7A1.2 1.2 0 0 0 12 8.5zm0 8.2a1.2 1.2 0 1 0 0 2.4 1.2 1.2 0 0 0 0-2.4z"/></svg>';
  DL.state.ICON_WARN = ICON_WARN;

  function networkLine() {
    const label = net.ssid ? T('Rete locale · %@', DL.esc(net.ssid)) : 'Rete locale attiva';
    return '<div class="m-net" data-k="net" data-fx="top">' + ICON_WIFI + '<span>' + label + '</span></div>';
  }

  function passwordRow() {
    // Password obbligatoria (Impostazioni): interruttore acceso e bloccato, come forceOn su iOS.
    if (DL.setting('requirePassword') && !pwOn) { pwOn = true; DL.state.sharePassword ??= ''; }
    const toggle = '<div data-k="pw" data-fx="ltr" class="m-pw-toggle' + (pwOn ? ' on' : '') + '">' + ICON_KEY +
      '<span class="m-pw-label">Proteggi con password</span>' +
      '<button class="m-switch' + (pwOn ? ' on' : '') + '" data-action="pw-toggle" role="switch" ' +
      'aria-checked="' + pwOn + '"><span class="m-knob"></span></button></div>';
    if (!pwOn) return toggle;
    const value = DL.state.sharePassword || '';
    return toggle + '<div class="m-pw-field" data-k="pwf" data-fx="top">' +
      '<input id="pw-input" class="m-pw-input" type="' + (pwVisible ? 'text' : 'password') + '" ' +
      'placeholder="Password..." value="' + DL.esc(value) + '" autocomplete="off" spellcheck="false">' +
      '<button class="m-icon-btn" data-action="pw-eye" aria-label="Mostra o nascondi">' +
      (pwVisible ? ICON_EYE_OFF : ICON_EYE) + '</button>' +
      '<button class="m-icon-btn m-ok' + (value ? ' on' : '') + '" data-action="pw-ok" aria-label="Conferma">' +
      ICON_CHECK + '</button></div>';
  }

  DL.state.passwordRow = passwordRow; // anche nella schermata Condividi, come PasswordSection

  DL.action('dev-toggle', () => { devOpen = !devOpen; DL.render(); });
  DL.action('dev-open', () => { if (!devOpen) { devOpen = true; DL.render(); } });

  // DevicesSection: sempre presente, chiusa di default; vuota mostra il segnaposto nativo.
  function devicesView(peers) {
    const rows = !peers.length
      ? '<div class="m-dev-empty">' + ICON_ANTENNA + '<span>Nessun dispositivo trovato</span>' +
        '<small>I dispositivi nelle vicinanze appariranno qui</small></div>'
      : peers.map((p) => {
      const busy = p.status === 'busy';
      const badge = busy ? '<span class="m-badge busy">Occupato</span>'
        : p.status === 'available' ? '<span class="m-badge available">Disponibile</span>' : '';
      return '<button class="row' + (busy ? ' busy' : '') + '" data-action="send" data-drop="peer" data-id="' +
        DL.esc(p.id) + '"' + (busy ? ' disabled' : '') + '>' +
        deviceIcon(p.os) + '<span class="row-text"><span class="row-top"><span class="row-name">' + DL.esc(p.name) +
        '</span>' + badge + '</span><small>' + DL.esc(OS_LABEL[p.os] || 'Mac') + '</small></span>' +
        (busy ? ICON_CLOCK : ICON_PLANE) + '</button>';
    }).join('');
    return '<div data-k="dev" data-fx="ltr" class="m-devices' + (devOpen ? ' open' : '') + '">' +
      '<button class="m-devices-head" data-action="dev-toggle"' + (devOpen ? '' : ' data-spring="dev-open"') + '>' + ICON_NETWORK +
      '<span>DropLink Vicini</span>' + ICON_CHEVRON_UP + '</button>' +
      (devOpen ? '<div class="m-devices-body" data-k="devb">' + (peers.length
        ? '<div class="m-dev-list" style="height:' + Math.min(peers.length, 2) * 52 + 'px">' + rows + '</div>' : rows) +
        '</div>' : '') + '</div>';
  }

  DL.mainSection(10, () => {
    refreshNetwork();
    const peers = DL.state.lanView().peers;
    // ContentView: header dall'alto, contenuto da sinistra, barra in basso in dissolvenza.
    return '<div class="m-home" data-k="home" data-fx="group">' +
      '<div class="m-strip"></div>' +
      '<div class="m-brand" data-k="brand" data-fx="top">' + LOGO + '<span>DropLink</span></div>' +
      networkLine() +
      '<button data-k="drop" data-fx="ltr" class="drop-zone m-drop' + (devOpen ? ' compact' : '') + '" data-drop="share" data-action="share-pick">' + ICON_TRAY +
      '<span class="m-drop-text">Trascina qui file/cartelle o clicca per selezionare</span>' +
      '<span class="m-drop-over">Rilascia per condividere</span></button>' +
      passwordRow() +
      devicesView(peers) +
      // ShareHomeView (AP-11): senza vicini e con isolamento, l'avviso sta sotto la lista.
      (!peers.length && link.isolated
        ? '<div class="m-ap-hint" data-k="aphint">' + ICON_WARN +
          '<span>Non vedi dispositivi? Questa rete potrebbe bloccare la comunicazione locale</span></div>' : '') +
      '<div class="m-bottom" data-k="bottom"><button class="m-btn m-btn-ghost" data-action="receive-start">' +
      ICON_DOWNLOAD + '<span>Ricevi file</span></button>' +
      '<button class="m-gear" data-action="open-settings" aria-label="Impostazioni">' + ICON_GEAR + '</button></div>' +
      '</div>';
  });

  DL.action('pw-toggle', () => {
    if (DL.setting('requirePassword')) return;
    pwOn = !pwOn;
    DL.state.sharePassword = pwOn ? '' : null;
    pwWanted = false;
    pwCaret = null;
    if (!pwOn) DL.invoke('set_share_password', { password: null }).catch(() => {});
    DL.render();
  });

  DL.action('pw-eye', () => {
    pwVisible = !pwVisible;
    pwWanted = true; // il click ha tolto il fuoco al campo: lo riportiamo dopo il render
    DL.render();
  });

  DL.action('pw-ok', () => {
    pwWanted = false;
    document.getElementById('pw-input')?.blur();
    DL.invoke('set_share_password', { password: DL.state.sharePassword || null }).catch(() => {});
    DL.flash('Password impostata');
  });

  // La password viaggia in DL.state.sharePassword man mano che si digita; nessun render qui.
  document.addEventListener('input', (e) => {
    if (e.target.id !== 'pw-input') return;
    DL.state.sharePassword = e.target.value;
    pwCaret = e.target.selectionStart;
  });
  document.addEventListener('keyup', (e) => {
    if (e.target.id === 'pw-input') pwCaret = e.target.selectionStart;
  });
  document.addEventListener('click', (e) => {
    if (e.target.id === 'pw-input') pwCaret = e.target.selectionStart;
  });
  document.addEventListener('focusin', (e) => {
    if (e.target.id === 'pw-input') pwWanted = true;
  });
  // Il blur causato dalla rimozione del nodo nel render non conta: il nodo non e' piu' nel documento.
  document.addEventListener('focusout', (e) => {
    if (e.target.id === 'pw-input') setTimeout(() => { if (e.target.isConnected) pwWanted = false; });
  });

  // Dopo ogni render (che sostituisce #content) ridà fuoco e cursore al campo password.
  new MutationObserver(() => {
    if (!pwWanted) return;
    const el = document.getElementById('pw-input');
    if (!el || document.activeElement === el) return;
    el.focus();
    const c = pwCaret == null ? el.value.length : Math.min(pwCaret, el.value.length);
    el.setSelectionRange(c, c);
  }).observe(document.getElementById('content'), { childList: true });
})();
