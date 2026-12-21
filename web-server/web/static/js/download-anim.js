(function () {
  'use strict';

  // Durata minima del loop (ms): prologo 600ms + almeno un ciclo arrow 900ms.
  const MIN_LOADING_MS = 1500;
  // Tempo dopo cui assumiamo che il download sia partito.
  const START_ASSUMED_MS = 1500;
  // Durata dello stato success prima di tornare freccia.
  const SUCCESS_HOLD_MS = 1200;

  function animate(el) {
    if (el.dataset.dlAnimating === '1') return;
    el.dataset.dlAnimating = '1';

    const t0 = performance.now();
    el.classList.add('is-loading');

    const markStarted = () => {
      const elapsed = performance.now() - t0;
      const wait = Math.max(0, MIN_LOADING_MS - elapsed);
      setTimeout(() => {
        el.classList.remove('is-loading');
        el.classList.add('is-success');

        setTimeout(() => {
          el.classList.remove('is-success');
          el.classList.add('is-reverting');

          setTimeout(() => {
            el.classList.remove('is-reverting');
            el.dataset.dlAnimating = '0';
          }, 520);
        }, SUCCESS_HOLD_MS);
      }, wait);
    };

    setTimeout(markStarted, START_ASSUMED_MS);
  }

  document.addEventListener('click', (e) => {
    const target = e.target.closest('[data-dl-animate]');
    if (!target) return;
    // Lascia che il browser segua il link (download nativo); parallelamente
    // avviamo l'animazione di feedback.
    animate(target);
  });
})();
