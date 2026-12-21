(function () {
  'use strict';

  // Mappa estensione → nome file SVG in /web/icons/
  // Gli SVG sono scaricati localmente; niente CDN runtime.
  const EXT_MAP = {
    // Documenti
    pdf: 'file-text', doc: 'file-text', docx: 'file-text', rtf: 'file-text',
    txt: 'file-text', md: 'file-text', odt: 'file-text', tex: 'file-text',
    // Fogli
    xls: 'file-spreadsheet', xlsx: 'file-spreadsheet', csv: 'file-spreadsheet',
    ods: 'file-spreadsheet', numbers: 'file-spreadsheet',
    // Presentazioni
    ppt: 'presentation', pptx: 'presentation', key: 'presentation', odp: 'presentation',
    // Immagini
    jpg: 'file-image', jpeg: 'file-image', png: 'file-image', gif: 'file-image',
    webp: 'file-image', svg: 'file-image', heic: 'file-image', avif: 'file-image',
    tiff: 'file-image', bmp: 'file-image', ico: 'file-image', raw: 'file-image',
    // Video
    mp4: 'file-video', mov: 'file-video', avi: 'file-video', mkv: 'file-video',
    webm: 'file-video', m4v: 'file-video', wmv: 'file-video', flv: 'file-video',
    // Audio
    mp3: 'file-audio', wav: 'file-audio', flac: 'file-audio', ogg: 'file-audio',
    m4a: 'file-audio', aac: 'file-audio', opus: 'file-audio', wma: 'file-audio',
    // Archivi
    zip: 'file-archive', rar: 'file-archive', '7z': 'file-archive', tar: 'file-archive',
    gz: 'file-archive', bz2: 'file-archive', xz: 'file-archive', zst: 'file-archive',
    // Codice
    js: 'file-code', ts: 'file-code', jsx: 'file-code', tsx: 'file-code',
    html: 'file-code', css: 'file-code', scss: 'file-code', py: 'file-code',
    rs: 'file-code', go: 'file-code', c: 'file-code', cpp: 'file-code',
    h: 'file-code', java: 'file-code', kt: 'file-code', swift: 'file-code',
    rb: 'file-code', php: 'file-code', sh: 'file-code', bash: 'file-code',
    yaml: 'file-code', yml: 'file-code', toml: 'file-code', xml: 'file-code',
    // JSON a parte (ha un'icona dedicata)
    json: 'file-json',
    // Eseguibili / pacchetti
    app: 'package', dmg: 'package', pkg: 'package', exe: 'package',
    msi: 'package', deb: 'package', rpm: 'package', apk: 'package',
    ipa: 'package', appimage: 'package',
    // Cifrati / lock
    gpg: 'file-lock', enc: 'file-lock', p12: 'file-lock', pem: 'file-lock',
    // Libri
    epub: 'book', mobi: 'book', azw: 'book', azw3: 'book',
  };

  const DEFAULT_ICON = 'file';
  const ICON_BASE = '/web/icons/';

  // Cache: name → Promise<string svgText>. Una sola fetch per icona riusata.
  const cache = new Map();

  function iconName(ext) {
    if (!ext) return DEFAULT_ICON;
    return EXT_MAP[ext.toLowerCase()] || DEFAULT_ICON;
  }

  function fetchIcon(name) {
    if (cache.has(name)) return cache.get(name);
    const p = fetch(ICON_BASE + name + '.svg', { credentials: 'omit' })
      .then((r) => (r.ok ? r.text() : null))
      .catch(() => null);
    cache.set(name, p);
    return p;
  }

  async function loadInto(el) {
    if (el.dataset.iconLoaded === '1') return;
    el.dataset.iconLoaded = '1';
    const ext = el.dataset.ext || '';
    const name = iconName(ext);
    let svg = await fetchIcon(name);
    if (!svg && name !== DEFAULT_ICON) svg = await fetchIcon(DEFAULT_ICON);
    if (!svg) return;
    el.innerHTML = svg;
  }

  function mount(root) {
    const scope = root || document;
    const targets = scope.querySelectorAll('[data-file-icon]:not([data-icon-loaded="1"])');
    if (!targets.length) return;

    if (!('IntersectionObserver' in window)) {
      targets.forEach(loadInto);
      return;
    }

    const io = new IntersectionObserver((entries, obs) => {
      entries.forEach((entry) => {
        if (entry.isIntersecting) {
          loadInto(entry.target);
          obs.unobserve(entry.target);
        }
      });
    }, { rootMargin: '200px 0px' });

    targets.forEach((el) => io.observe(el));
  }

  window.__droplinkIcons = { mount: mount };

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', function () { mount(); });
  } else {
    mount();
  }
})();
