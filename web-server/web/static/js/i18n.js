(function () {
  'use strict';

  let bundle = {};
  let share = {};

  function interpolate(str, vars) {
    if (!vars) return str;
    return str.replace(/\{(\w+)\}/g, function (_, k) {
      return k in vars ? vars[k] : '{' + k + '}';
    });
  }

  function translate(key, vars) {
    const v = bundle[key];
    if (v === undefined) {
      console.warn('[i18n] missing key:', key);
      return '[' + key + ']';
    }
    return interpolate(v, vars);
  }

  // Risolve una stringa "$share:foo" in share.foo. Altrimenti ritorna invariato.
  function resolveShareRef(value) {
    if (typeof value === 'string' && value.indexOf('$share:') === 0) {
      const k = value.slice('$share:'.length);
      return k in share ? share[k] : '';
    }
    return value;
  }

  function readVars(el) {
    const raw = el.getAttribute('data-i18n-vars');
    if (!raw) return null;
    let parsed;
    try { parsed = JSON.parse(raw); } catch (e) {
      console.warn('[i18n] invalid data-i18n-vars JSON on', el, raw);
      return null;
    }
    Object.keys(parsed).forEach(function (k) {
      parsed[k] = resolveShareRef(parsed[k]);
    });
    return parsed;
  }

  function applyOsGating(root) {
    root.querySelectorAll('[data-os-required]').forEach(function (el) {
      if (!share.storeUrl) el.remove();
    });
  }

  function applyShareRefs(root) {
    // Risolve attributi che contengono "$share:KEY" (es. href="$share:storeUrl")
    root.querySelectorAll('*').forEach(function (el) {
      for (let i = 0; i < el.attributes.length; i++) {
        const attr = el.attributes[i];
        if (typeof attr.value === 'string' && attr.value.indexOf('$share:') === 0) {
          const k = attr.value.slice('$share:'.length);
          el.setAttribute(attr.name, k in share ? share[k] : '');
        }
      }
    });
  }

  function applyDom(root) {
    // Override: quando OS è sconosciuto, mostra la versione GENERIC del banner.
    if (!share.os) {
      root.querySelectorAll('[data-i18n="BANNER_AVAILABLE_FOR"]').forEach(function (el) {
        el.setAttribute('data-i18n', 'BANNER_AVAILABLE_GENERIC');
        el.removeAttribute('data-i18n-vars');
      });
    }
    applyOsGating(root);
    applyShareRefs(root);
    root.querySelectorAll('[data-i18n]').forEach(function (el) {
      el.textContent = translate(el.getAttribute('data-i18n'), readVars(el));
    });
    root.querySelectorAll('[data-i18n-html]').forEach(function (el) {
      el.innerHTML = translate(el.getAttribute('data-i18n-html'), readVars(el));
    });
    root.querySelectorAll('[data-i18n-attr]').forEach(function (el) {
      const spec = el.getAttribute('data-i18n-attr');
      const vars = readVars(el);
      spec.split(';').forEach(function (pair) {
        const idx = pair.indexOf(':');
        if (idx <= 0) return;
        const attr = pair.slice(0, idx).trim();
        const key = pair.slice(idx + 1).trim();
        if (!attr || !key) return;
        el.setAttribute(attr, translate(key, vars));
      });
    });
  }

  function bootFallback() {
    console.error('[i18n] bootstrap missing or invalid');
    window.__droplink = {
      lang: 'en', dir: 'ltr', share: {},
      t: function (k) { return '[' + k + ']'; },
      applyDom: function () {}
    };
  }

  const node = document.getElementById('__droplink-bootstrap');
  if (!node) { bootFallback(); return; }

  let data;
  try { data = JSON.parse(node.textContent); }
  catch (e) { bootFallback(); return; }

  bundle = data.t || {};
  share = data.share || {};
  // Il frammento (#node_id del mittente) non arriva al server: lo aggiunge la pagina.
  if (share.deepLink) share.deepLink += location.hash;
  window.__droplink = {
    lang: data.lang,
    dir: data.dir,
    share: share,
    t: translate,
    applyDom: applyDom
  };

  function run() {
    applyDom(document);
    document.dispatchEvent(new CustomEvent('droplink:i18n-ready'));
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', run);
  } else {
    run();
  }
})();
