// static/js/name-marquee.js — marquee avanti-e-indietro per nomi file che traboccano.
// Aggiunge .is-overflowing a .file-card__name solo quando scrollWidth > clientWidth;
// l'animazione CSS usa --overflow-px e --marquee-duration impostate qui.

(function () {
  'use strict';

  function refresh(root) {
    var nodes = (root || document).querySelectorAll('.file-card__name');
    for (var i = 0; i < nodes.length; i++) {
      var el = nodes[i];
      var overflow = el.scrollWidth - el.clientWidth;
      if (overflow > 1) {
        el.style.setProperty('--overflow-px', overflow + 'px');
        el.style.setProperty('--marquee-duration', Math.min(18, 4 + overflow / 30).toFixed(2) + 's');
        el.classList.add('is-overflowing');
      } else {
        el.classList.remove('is-overflowing');
        el.style.removeProperty('--overflow-px');
        el.style.removeProperty('--marquee-duration');
      }
    }
  }

  var resizeTimer = null;
  window.addEventListener('resize', function () {
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(function () { refresh(); }, 150);
  });

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', function () { refresh(); });
  } else {
    refresh();
  }
  // ri-misura quando i font custom sono pronti (cambiano le metriche del testo)
  if (document.fonts && document.fonts.ready) {
    document.fonts.ready.then(function () { refresh(); });
  }

  window.__droplinkMarquee = { refresh: refresh };
})();
