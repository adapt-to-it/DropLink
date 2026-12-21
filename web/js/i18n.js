(function () {
  'use strict';

  const SUPPORTED = ['en', 'it', 'fr', 'de', 'es', 'ar', 'el', 'ru', 'zh'];
  const RTL = new Set(['ar']);
  const STORE_URLS = {
    ios: 'https://apps.apple.com/app/droplink/id6744749117',
    android: null,
    macos: 'https://apps.apple.com/app/droplink/id6744749117?mt=12',
    windows: 'https://apps.microsoft.com/detail/9ndjb6t120sd',
    linux: null
  };
  const OS_LABEL = {
    ios: 'iOS',
    android: 'Android',
    macos: 'macOS',
    windows: 'Windows',
    linux: 'Linux'
  };

  let bundle = {};
  let share = {};

  function pickLang() {
    // Override via querystring: ?lang=xx (utile per test/debug)
    try {
      const qs = new URLSearchParams(window.location.search);
      const q = qs.get('lang');
      if (q && SUPPORTED.indexOf(q.toLowerCase()) !== -1) return q.toLowerCase();
    } catch (e) {}
    const list = (navigator.languages && navigator.languages.length)
      ? navigator.languages
      : [navigator.language || 'en'];
    for (const tag of list) {
      if (!tag) continue;
      const short = String(tag).toLowerCase().split('-')[0];
      if (SUPPORTED.indexOf(short) !== -1) return short;
    }
    return 'en';
  }

  function detectOs() {
    const uaData = navigator.userAgentData;
    if (uaData && uaData.platform) {
      const p = uaData.platform.toLowerCase();
      if (p.indexOf('android') !== -1) return 'android';
      if (p.indexOf('ios') !== -1) return 'ios';
      if (p.indexOf('mac') !== -1) return 'macos';
      if (p.indexOf('win') !== -1) return 'windows';
      if (p.indexOf('linux') !== -1) return 'linux';
    }
    const ua = (navigator.userAgent || '').toLowerCase();
    if (/android/.test(ua)) return 'android';
    if (/iphone|ipad|ipod/.test(ua)) return 'ios';
    if (/mac os x|macintosh/.test(ua)) {
      if (navigator.maxTouchPoints > 1 && /mac/.test(ua)) return 'ios';
      return 'macos';
    }
    if (/windows/.test(ua)) return 'windows';
    if (/linux/.test(ua)) return 'linux';
    return null;
  }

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

  function bootFallback(reason) {
    console.error('[i18n] bootstrap failed:', reason);
    window.__droplink = {
      lang: 'en', dir: 'ltr', share: {},
      t: function (k) { return '[' + k + ']'; },
      applyDom: function () {}
    };
    document.dispatchEvent(new CustomEvent('droplink:i18n-ready'));
  }

  const lang = pickLang();
  const dir = RTL.has(lang) ? 'rtl' : 'ltr';
  document.documentElement.lang = lang;
  document.documentElement.dir = dir;

  const os = detectOs();
  share = {
    os: os,
    osLabel: os ? OS_LABEL[os] : null,
    storeUrl: os ? STORE_URLS[os] : null,
    fileCount: 0,
    totalSizeFmt: ''
  };

  fetch('/web/i18n/' + lang + '.json')
    .then(function (r) {
      if (!r.ok) throw new Error('HTTP ' + r.status);
      return r.json();
    })
    .then(function (data) {
      bundle = data;
      window.__droplink = {
        lang: lang,
        dir: dir,
        share: share,
        t: translate,
        applyDom: applyDom
      };
      applyDom(document);
      document.dispatchEvent(new CustomEvent('droplink:i18n-ready'));
    })
    .catch(function (e) { bootFallback(e); });
})();
