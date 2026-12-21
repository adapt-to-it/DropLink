// Finestra Impostazioni: schede Generale, Rete, Permessi, Info. Stile e sezioni come SettingsView iOS.
(function () {
  'use strict';

  const invoke = (cmd, args) => window.__TAURI__.core.invoke(cmd, args);

  const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({
    '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;',
  }[c]));

  // Icone inline: viewBox 24, tratto currentColor 1.8.
  const PATHS = {
    gear: '<circle cx="12" cy="12" r="3"/><path d="M12 2.5v3M12 18.5v3M2.5 12h3M18.5 12h3M5.3 5.3l2.1 2.1M16.6 16.6l2.1 2.1M5.3 18.7l2.1-2.1M16.6 7.4l2.1-2.1"/>',
    network: '<rect x="9" y="3" width="6" height="5" rx="1"/><rect x="2" y="16" width="6" height="5" rx="1"/><rect x="16" y="16" width="6" height="5" rx="1"/><path d="M12 8v4M5 16v-4h14v4"/>',
    shieldLock: '<path d="M12 2.5l8 3v6c0 5-3.5 8.5-8 10-4.5-1.5-8-5-8-10v-6z"/><rect x="9" y="11" width="6" height="5" rx="1"/><path d="M10 11V9.5a2 2 0 0 1 4 0V11"/>',
    info: '<circle cx="12" cy="12" r="9"/><path d="M12 11v5.5M12 7.5h.01"/>',
    shield: '<path d="M12 2.5l8 3v6c0 5-3.5 8.5-8 10-4.5-1.5-8-5-8-10v-6z"/>',
    laptop: '<rect x="3" y="4" width="18" height="12" rx="2"/><path d="M2 20h20"/>',
    server: '<rect x="3" y="4" width="18" height="7" rx="2"/><rect x="3" y="13" width="18" height="7" rx="2"/><path d="M7 7.5h.01M7 16.5h.01"/>',
    radio: '<circle cx="12" cy="12" r="2"/><path d="M7.8 7.8a6 6 0 0 0 0 8.4M16.2 7.8a6 6 0 0 1 0 8.4M4.9 4.9a10 10 0 0 0 0 14.2M19.1 4.9a10 10 0 0 1 0 14.2"/>',
    check: '<circle cx="12" cy="12" r="9"/><path d="M8 12.5l2.5 2.5L16 9.5"/>',
    power: '<path d="M12 3v8"/><path d="M6.3 6.8a8 8 0 1 0 11.4 0"/>',
    lock: '<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>',
    wifi: '<path d="M2 9a15 15 0 0 1 20 0M5 12.5a10 10 0 0 1 14 0M8.5 16a5 5 0 0 1 7 0"/><path d="M12 19.5h.01"/>',
    bell: '<path d="M6 16v-5a6 6 0 0 1 12 0v5l2 2H4z"/><path d="M10 21h4"/>',
    location: '<path d="M12 21s-7-6.2-7-11.5a7 7 0 0 1 14 0C19 14.8 12 21 12 21z"/><circle cx="12" cy="9.5" r="2.5"/>',
    send: '<path d="M22 2L11 13M22 2l-7 20-4-9-9-4z"/>',
    alert: '<circle cx="12" cy="12" r="9"/><path d="M12 7v6M12 16.5h.01"/>',
    chevron: '<path d="M9 6l6 6-6 6"/>',
  };

  const icon = (name, size = 18, cls = '') =>
    `<svg class="st-ico ${cls}" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${PATHS[name]}</svg>`;

  // Preferenze condivise in localStorage: valori '1' / '0'.
  const FLAGS = {
    discoverable: ['dl.discoverable', '1'],
    autoAccept: ['dl.autoAccept', '0'],
    requirePassword: ['dl.requirePassword', '0'],
    loginItem: ['dl.loginItem', '0'], // copia di SMAppService, riletta a ogni apertura
  };
  // Flag che vivono nel sistema o nel core: il comando applica, un errore rimette l'interruttore.
  const APPLY = {
    discoverable: (on) => invoke('set_discoverable', { discoverable: on }),
    loginItem: (on) => invoke('login_item', { enable: on }),
  };
  const flag = (k) => (localStorage.getItem(FLAGS[k][0]) ?? FLAGS[k][1]) === '1';
  const setFlag = (k, on) => localStorage.setItem(FLAGS[k][0], on ? '1' : '0');

  // Pagine di Impostazioni di Sistema, come SettingsPane su macOS.
  const PANES = {
    localNetwork: 'x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_LocalNetwork',
    notifications: 'x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=it.mabba.DropLink',
    location: 'x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_LocationServices',
  };

  const links = (version) => ({
    feedback: 'mailto:info@droplnk.app?subject=' + encodeURIComponent('Feedback DropLink ' + OS_NAME),
    bug: 'mailto:info@droplnk.app?subject=' + encodeURIComponent('Bug DropLink ' + OS_NAME + ' v' + version),
    privacy: 'https://droplnk.app/privacy/',
  });

  const OS = document.documentElement.dataset.os;
  const OS_NAME = { macos: 'macOS', windows: 'Windows', linux: 'Linux' }[OS];
  const TABS = [
    { id: 'general', label: 'Generale', icon: 'gear' },
    { id: 'network', label: 'Rete', icon: 'network' },
    { id: 'permissions', label: 'Permessi', icon: 'shieldLock' },
    { id: 'info', label: 'Info', icon: 'info' },
  ];

  const st = {
    tab: 'general',
    version: '—',
    name: '',
    port: 0,
    net: {},
  };

  const head = (name, label) => `<div class="st-head">${icon(name, 12)}<span>${label}</span></div>`;
  const divider = '<div class="st-div"></div>';
  const val = (v) => (v ? esc(v) : '—');

  function toggleRow(ico, title, sub, key) {
    const on = flag(key);
    return `<div class="st-row">${icon(ico)}<div class="st-txt"><span class="st-title">${title}</span><span class="st-sub">${sub}</span></div>` +
      `<button type="button" class="m-switch${on ? ' on' : ''}" role="switch" aria-checked="${on}" data-action="toggle" data-flag="${key}"><i class="m-knob"></i></button></div>`;
  }

  function linkRow(ico, title, sub, attrs) {
    return `<button type="button" class="st-row st-link" ${attrs}>${icon(ico)}<div class="st-txt"><span class="st-title">${title}</span><span class="st-sub">${sub}</span></div>${icon('chevron', 16, 'st-chev')}</button>`;
  }

  function infoRow(title, value) {
    return `<div class="st-row"><div class="st-txt"><span class="st-title">${title}</span></div><span class="st-val">${val(value)}</span></div>`;
  }

  function generale() {
    return `
      <section class="m-card st-card">
        ${head('laptop', 'IDENTITÀ')}
        <input class="st-input st-name" id="st-name" type="text" maxlength="64" spellcheck="false" value="${esc(st.name)}">
        <span class="st-sub st-mono">${OS === 'macos' ? T('Mac · DropLink %@', esc(st.version)) : OS_NAME + ' · DropLink ' + esc(st.version)}</span>
      </section>
      <section class="m-card st-card">
        ${head('power', 'AVVIO')}
        ${toggleRow('power', 'Apri al login', OS === 'macos' ? 'DropLink parte con il Mac, nella menu bar' : "DropLink parte all'accesso, nell'area di notifica", 'loginItem')}
      </section>
      <section class="m-card st-card">
        ${head('shield', 'PRIVACY')}
        ${toggleRow('radio', 'Rilevabile', 'Visibile ai dispositivi vicini', 'discoverable')}
        ${divider}
        ${toggleRow('check', 'Accetta automaticamente', 'Da chiunque nella stessa rete', 'autoAccept')}
        ${divider}
        ${toggleRow('lock', 'Password obbligatoria', 'Sempre quando condividi via link', 'requirePassword')}
      </section>`;
  }

  function rete() {
    return `
      <section class="m-card st-card">
        ${head('server', 'SERVER')}
        <div class="st-row">
          <div class="st-txt"><span class="st-title">Porta</span><span class="st-sub">Tra 1024 e 65535</span></div>
          <input class="st-input st-port st-port-in" id="st-port" type="number" min="1024" max="65535" step="1" inputmode="numeric" value="${st.port || ''}">
          <span class="st-saved" id="st-saved">Salvato</span>
        </div>
        <div class="st-err st-port-err" id="st-port-err" hidden></div>
      </section>
      <section class="m-card st-card">
        ${head('network', 'RETE')}
        ${infoRow('IP', st.net.local_ip)}
        ${divider}
        ${infoRow('Rete', st.net.ssid || st.net.connection_type)}
        ${divider}
        ${infoRow('Host', st.net.hostname)}
      </section>`;
  }

  function permessi() {
    const open = 'Apri in Impostazioni di Sistema';
    return `
      <section class="m-card st-card">
        ${head('shieldLock', 'PERMESSI')}
        ${linkRow('wifi', 'Rete locale', open, 'data-action="pane" data-pane="localNetwork"')}
        ${divider}
        ${linkRow('bell', 'Notifiche', open, 'data-action="pane" data-pane="notifications"')}
        ${divider}
        ${linkRow('location', 'Posizione (nome della rete Wi-Fi)', open, 'data-action="pane" data-pane="location"')}
      </section>`;
  }

  function info() {
    return `
      <section class="m-card st-card">
        ${head('info', 'INFO & DIAGNOSTICA')}
        ${linkRow('send', 'Invia feedback', 'Idee, suggerimenti, miglioramenti', 'data-action="link" data-link="feedback"')}
        ${divider}
        ${linkRow('alert', 'Comunica bug', 'Segnala un problema riscontrato', 'data-action="link" data-link="bug"')}
        ${divider}
        ${linkRow('shield', 'Privacy policy', 'droplnk.app/privacy', 'data-action="link" data-link="privacy"')}
      </section>
      <footer class="st-foot">
        <span class="st-foot-name">DropLink</span>
        <span class="st-foot-ver">${T('Versione %@', esc(st.version))}</span>
      </footer>`;
  }

  const PAGES = { general: generale, network: rete, permissions: permessi, info };

  function render() {
    document.getElementById('tabs').innerHTML = TABS.map((t) =>
      `<button type="button" class="st-tab${t.id === st.tab ? ' on' : ''}" data-action="tab" data-tab="${t.id}">` +
      `${icon(t.icon, 20, 'st-tab-ico')}<span>${t.label}</span></button>`).join('');
    document.getElementById('page').innerHTML = PAGES[st.tab]();
  }

  async function openTarget(url) {
    if (!url) return;
    try {
      await invoke('open_file', { path: url });
    } catch (err) {
      console.error(err);
    }
  }

  async function loadNet() {
    try {
      const [net, ssid] = await Promise.all([invoke('get_network_info'), invoke('wifi_ssid').catch(() => null)]);
      st.net = { ...net, ssid: ssid || (net && net.ssid) };
    } catch (err) {
      console.error(err);
      st.net = {};
    }
  }

  async function loadAll() {
    const [version, name, cfg] = await Promise.all([
      invoke('get_version').catch(() => ''),
      invoke('get_display_name').catch(() => ''),
      invoke('get_config').catch(() => ({})),
    ]);
    st.version = version || '—';
    st.name = name || '';
    st.port = Number(cfg && cfg.port) || 0;
    setFlag('loginItem', await invoke('login_item', {}).catch(() => false));
    await loadNet();
  }

  // Nome: salva su Invio o alla perdita del fuoco; vuoto o invariato non invia nulla.
  async function saveName(input) {
    const name = input.value.trim();
    if (name && name !== st.name) {
      try {
        await invoke('set_display_name', { name });
        st.name = name;
        localStorage.setItem('dl.name', name); // riapplicato da splash.js all'avvio
      } catch (err) {
        console.error(err);
      }
    }
    input.value = st.name;
  }

  let savedTimer = 0;
  function flashSaved() {
    const el = document.getElementById('st-saved');
    if (!el) return;
    el.classList.add('on');
    clearTimeout(savedTimer);
    savedTimer = setTimeout(() => el.classList.remove('on'), 2000);
  }

  function setPortError(msg) {
    const err = document.getElementById('st-port-err');
    const input = document.getElementById('st-port');
    if (err) {
      err.textContent = msg;
      err.hidden = !msg;
    }
    if (input) input.classList.toggle('st-invalid', !!msg);
  }

  // Porta: valida 1024-65535, poi get_config, imposta la porta e update_config.
  async function savePort() {
    const input = document.getElementById('st-port');
    if (!input) return;
    const p = Number(input.value);
    if (!Number.isInteger(p) || p < 1024 || p > 65535) {
      setPortError('Porta non valida: usa un valore tra 1024 e 65535');
      return;
    }
    setPortError('');
    if (p === st.port) return;
    try {
      const cfg = await invoke('get_config');
      cfg.port = p;
      await invoke('update_config', { configJson: JSON.stringify(cfg) });
      st.port = p;
      localStorage.setItem('dl.port', String(p)); // letta da splash.js al prossimo avvio
      flashSaved();
    } catch (err) {
      setPortError(DL.errorText(String(err)));
      console.error(err);
    }
  }

  document.body.addEventListener('click', async (e) => {
    const el = e.target.closest('[data-action]');
    if (!el) return;
    switch (el.dataset.action) {
      case 'tab':
        st.tab = el.dataset.tab;
        render();
        if (st.tab === 'network') {
          await loadNet();
          if (st.tab === 'network') render();
        }
        break;
      case 'toggle': {
        const key = el.dataset.flag;
        const on = !flag(key);
        setFlag(key, on);
        el.classList.toggle('on', on);
        el.setAttribute('aria-checked', String(on));
        if (APPLY[key]) {
          try {
            await APPLY[key](on);
          } catch (err) {
            setFlag(key, !on);
            el.classList.toggle('on', !on);
            el.setAttribute('aria-checked', String(!on));
            console.error(err);
          }
        }
        break;
      }
      case 'pane':
        await openTarget(PANES[el.dataset.pane]);
        break;
      case 'link':
        await openTarget(links(st.version)[el.dataset.link]);
        break;
    }
  });

  document.addEventListener('keydown', (e) => {
    // Esc chiude le Impostazioni come il pulsante di chiusura (BUG-20).
    if (e.key === 'Escape') return window.__TAURI__.window.getCurrentWindow().close();
    if (e.key !== 'Enter') return;
    // Invio toglie il fuoco: salva focusout, una volta sola (BUG-26).
    if (e.target.id === 'st-name' || e.target.id === 'st-port') e.target.blur();
  });

  document.addEventListener('focusout', (e) => {
    if (e.target.id === 'st-name') saveName(e.target);
    else if (e.target.id === 'st-port') savePort();
  });

  render();
  loadAll().then(render);
})();
