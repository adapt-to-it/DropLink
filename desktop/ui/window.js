// Sistema sul documento (html.macos, .windows, .linux): la UI è una sola, il CSS cambia solo i controlli
// della finestra e il pannello. Su Windows e Linux minimizza e chiudi stanno a destra, al posto dei semafori.
(function () {
  'use strict';
  const ua = navigator.userAgent;
  const os = /Windows/.test(ua) ? 'windows' : /Linux/.test(ua) ? 'linux' : 'macos';
  document.documentElement.classList.add(os);
  document.documentElement.dataset.os = os;
  if (os === 'macos') return;
  const bar = document.createElement('div');
  bar.className = 'win-ctl';
  const icon = (d) => '<svg width="10" height="10" viewBox="0 0 10 10"><path d="' + d + '" stroke="currentColor" fill="none"/></svg>';
  bar.innerHTML = '<button data-win="minimize" aria-label="Minimize">' + icon('M0 5.5h10') + '</button>' +
    '<button data-win="close" aria-label="Close">' + icon('M0 0l10 10M10 0L0 10') + '</button>';
  // close sulla principale passa da CloseRequested: torna pannello, come il semaforo rosso.
  bar.addEventListener('click', (e) => {
    const b = e.target.closest('[data-win]');
    if (b) window.__TAURI__.window.getCurrentWindow()[b.dataset.win]();
  });
  document.body.append(bar);
})();
