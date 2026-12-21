// Lingue come la nativa: chiavi = testo italiano, dizionari in i18n/<lingua>.json generati dai cataloghi
// .xcstrings delle app Apple (scripts/i18n.py). La lingua la sceglie macOS (comando lang).
// I testi fissi si traducono da soli quando entrano nella pagina; quelli con parametri passano da T().
(function () {
  'use strict';

  let dict = {};
  const ATTRS = ['placeholder', 'title', 'aria-label'];

  // T('%lld file', 3): %@ / %lld / %d nell'ordine, %1$@ per posizione, %% resta %.
  window.T = (key, ...args) => {
    let i = 0, v = dict[key] ?? key;
    // Plurali dei cataloghi (one/other, in arabo anche zero/two/few/many): li sceglie il primo numero.
    if (typeof v === 'object') v = v[new Intl.PluralRules(document.documentElement.lang).select(args[0])] ?? v.other;
    return v.replace(/%(?:(\d+)\$)?(@|lld|ld|d|%)/g, (_, n, k) =>
      k === '%' ? '%' : String(args[n ? n - 1 : i++] ?? ''));
  };

  function translate(node) {
    if (node.nodeType === 3) {
      const t = node.data.trim(), v = t && dict[t];
      if (typeof v === 'string' && v !== t) node.data = node.data.replace(t, v);
      return;
    }
    if (node.nodeType !== 1) return;
    for (const a of ATTRS) {
      const v = node.getAttribute(a), d = v && dict[v];
      if (d) node.setAttribute(a, d);
    }
    for (const c of node.childNodes) translate(c);
  }

  window.I18N = (async () => {
    const lang = await window.__TAURI__.core.invoke('lang').catch(() => 'it');
    document.documentElement.lang = lang;
    if (lang === 'ar') document.documentElement.dir = 'rtl';
    if (lang === 'it') return;
    dict = await fetch('i18n/' + lang + '.json').then((r) => r.json()).catch(() => ({}));
    translate(document.documentElement);
    new MutationObserver((list) => {
      for (const m of list) {
        if (m.type === 'childList') m.addedNodes.forEach(translate);
        else translate(m.target);
      }
    }).observe(document.documentElement, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ATTRS });
  })();
})();
