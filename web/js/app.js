// web/js/app.js — DropLink LAN web UI

(function () {
  'use strict';

  const heroEyebrow = document.getElementById('hero-eyebrow');
  const passwordPanel = document.getElementById('password-panel');
  const emptySection = document.getElementById('empty-section');
  const downloadSection = document.getElementById('download-section');
  const downloadList = document.getElementById('download-list');
  const downloadBadge = document.getElementById('download-panel-badge');
  const downloadAllBtn = document.getElementById('download-all-btn');
  const uploadSection = document.getElementById('upload-section');
  const result = document.getElementById('result');

  let authToken = null;
  let pendingMode = null;
  let preparingInterval = null;
  let lastFileCount = -1;
  let selectedFiles = [];

  // ── i18n bridge ──────────────────────────────────────────────

  function t(key, vars) {
    if (window.__droplink && window.__droplink.t) return window.__droplink.t(key, vars);
    return '[' + key + ']';
  }
  function applyDom(root) {
    if (window.__droplink && window.__droplink.applyDom) window.__droplink.applyDom(root || document);
  }
  function setShare(patch) {
    if (!window.__droplink || !window.__droplink.share) return;
    Object.assign(window.__droplink.share, patch);
  }

  // ── helpers ──────────────────────────────────────────────────

  function formatSize(b) {
    if (b >= 1073741824) return (b / 1073741824).toFixed(1) + ' GB';
    if (b >= 1048576) return (b / 1048576).toFixed(1) + ' MB';
    if (b >= 1024) return (b / 1024).toFixed(1) + ' KB';
    return b + ' B';
  }

  function getExt(name) {
    const i = name.lastIndexOf('.');
    return i >= 0 ? name.slice(i + 1).toLowerCase() : '';
  }

  function showError(msgKey, vars) {
    if (!result) return;
    result.hidden = false;
    result.className = 'result error';
    result.textContent = msgKey ? t(msgKey, vars) : '';
  }
  function hideResult() {
    if (!result) return;
    result.hidden = true;
    result.textContent = '';
    result.className = 'result';
  }

  const EYEBROW_VARIANT = {
    EYEBROW_SHARE: '',
    EYEBROW_AUTH: '',
    EYEBROW_WAITING: 'section__eyebrow--red'
  };
  function setEyebrow(key) {
    if (!heroEyebrow) return;
    const span = heroEyebrow.querySelector('[data-i18n]');
    if (!span) return;
    span.setAttribute('data-i18n', key);
    heroEyebrow.classList.remove('section__eyebrow--red', 'section__eyebrow--blue');
    const mod = EYEBROW_VARIANT[key];
    if (mod) heroEyebrow.classList.add(mod);
    document.body.classList.toggle('page-expired', key === 'EYEBROW_WAITING');
    applyDom(heroEyebrow);
  }
  function hideAllHeroPanels() {
    if (passwordPanel) passwordPanel.hidden = true;
    if (emptySection) emptySection.hidden = true;
    if (downloadSection) downloadSection.hidden = true;
    if (uploadSection) uploadSection.hidden = true;
  }
  function showPanel(panel, eyebrowKey) {
    hideAllHeroPanels();
    if (panel) panel.hidden = false;
    setEyebrow(eyebrowKey || 'EYEBROW_SHARE');
  }

  // ── boot ─────────────────────────────────────────────────────

  async function init() {
    try {
      const res = await fetch('/status');
      if (!res.ok) { showPanel(emptySection, 'EYEBROW_WAITING'); return; }
      const data = await res.json();

      // Su HTTP passa a HTTPS solo se questo browser risolve e raggiunge un nome LAN.
      // Un router con protezione dal DNS rebinding scarta l'IPv4 privato: resta il nome IPv6.
      // Vince il primo nome che risponde entro 2 s; altrimenti la pagina resta su HTTP.
      const httpsUrls = [data.https_url, data.https_url_v6].filter(Boolean);
      if (location.protocol === 'http:' && httpsUrls.length) {
        try {
          const signal = AbortSignal.timeout(2000);
          const url = await Promise.any(httpsUrls.map(u =>
            fetch(u + '/health', { mode: 'no-cors', signal }).then(() => u)));
          location.replace(url + location.pathname + location.search + location.hash);
          return;
        } catch (e) {}
      }

      if (data.password_protected === true) {
        if (data.receiving_enabled) pendingMode = 'upload';
        else if (data.shared_files_count > 0 || data.preparing) pendingMode = 'download';
        else { showPanel(emptySection, 'EYEBROW_WAITING'); return; }
        showPasswordForm();
      } else if (data.receiving_enabled) {
        showUploadMode();
      } else if (data.shared_files_count > 0 || data.preparing) {
        showDownloadMode();
        if (data.preparing) startPreparingPoll();
      } else {
        showPanel(emptySection, 'EYEBROW_WAITING');
      }
    } catch (e) {
      showPanel(emptySection, 'EYEBROW_WAITING');
    }
  }

  function startPreparingPoll() {
    if (preparingInterval) return;
    preparingInterval = setInterval(async function () {
      try {
        const res = await fetch('/status');
        if (!res.ok) return;
        const data = await res.json();
        const count = data.shared_files_count || 0;
        if (count !== lastFileCount) {
          lastFileCount = count;
          showDownloadMode();
        }
        if (!data.preparing) {
          clearInterval(preparingInterval);
          preparingInterval = null;
          showDownloadMode();
        }
      } catch (e) {}
    }, 2000);
  }

  // ── password ─────────────────────────────────────────────────

  function showPasswordForm() {
    showPanel(passwordPanel, 'EYEBROW_AUTH');

    const form = document.getElementById('password-form');
    const input = document.getElementById('password-input');
    const btn = document.getElementById('password-submit');
    const err = document.getElementById('password-error');

    // La chiave resta in data-i18n: al cambio lingua il messaggio si ritraduce.
    function showAuthError(key) {
      form.classList.add('is-denied');
      err.setAttribute('data-i18n', key);
      err.textContent = t(key);
      err.hidden = false;
    }

    if (form.dataset.bound === '1') return;
    form.dataset.bound = '1';

    form.addEventListener('submit', async function (ev) {
      ev.preventDefault();
      const pw = input.value;
      if (!pw) return;
      btn.disabled = true;
      input.disabled = true;
      err.hidden = true;
      form.classList.remove('is-denied', 'is-unlocked');

      try {
        const res = await fetch('/auth', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ password: pw })
        });
        const data = await res.json().catch(function () { return {}; });

        if (res.ok && data.token) {
          authToken = data.token;
          form.classList.add('is-unlocked');
          setTimeout(function () {
            if (pendingMode === 'download') showDownloadMode();
            else showUploadMode();
          }, 650);
          return;
        }

        let key = 'ERR_ERROR';
        // Le app fino alla 3.0.1 non inviano data.code.
        if (res.status === 401 && data.code !== 'password_required') key = 'PW_ERROR';
        else if (res.status === 429) key = 'ERR_RATE_LIMITED';
        showAuthError(key);
        input.value = '';
      } catch (e) {
        showAuthError('ERR_ERROR');
      }
      btn.disabled = false;
      input.disabled = false;
      input.focus();
    });

    input.focus();
  }

  // ── download list render ─────────────────────────────────────

  function buildFileCard(file) {
    const href = file.id
      ? ('/download/' + file.id + (authToken ? '?token=' + encodeURIComponent(authToken) : ''))
      : null;
    const ext = getExt(file.name);
    const card = document.createElement('div');
    card.className = 'file-card';

    const meta = document.createElement('div');
    meta.className = 'file-card__meta';
    const icon = document.createElement('span');
    icon.className = 'file-card__icon';
    icon.setAttribute('data-file-icon', '');
    icon.setAttribute('data-ext', ext);
    icon.setAttribute('aria-hidden', 'true');
    const info = document.createElement('div');
    info.className = 'file-card__info';
    const name = document.createElement('span');
    name.className = 'file-card__name';
    name.title = file.name;
    const nameText = document.createElement('span');
    nameText.className = 'file-card__name-text';
    nameText.textContent = file.name;
    name.appendChild(nameText);
    const size = document.createElement('span');
    size.className = 'file-card__size';
    size.textContent = formatSize(file.size);
    info.appendChild(name);
    info.appendChild(size);
    meta.appendChild(icon);
    meta.appendChild(info);
    card.appendChild(meta);

    if (href) {
      const link = document.createElement('a');
      link.href = href;
      link.setAttribute('download', file.name);
      link.className = 'file-card__dl btn btn--primary dl-anim';
      link.setAttribute('data-dl-animate', '');
      link.setAttribute('data-i18n-attr', 'aria-label:FILE_CARD_DOWNLOAD_ARIA');
      link.setAttribute('data-i18n-vars', JSON.stringify({ name: file.name }));
      link.innerHTML =
        '<svg class="btn__icon dl-anim__icon" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' +
          '<path class="dl-anim__tray" d="M21 15v4a2 2 0 01-2 2H5a2 2 0 01-2-2v-4"/>' +
          '<path class="dl-anim__arrow" d="M12 3 L12 15 M7 10 L12 15 L17 10"/>' +
        '</svg>' +
        '<span class="file-card__dl-label" data-i18n="FILE_DOWNLOAD"></span>';
      bindFastDownload(link, file);
      card.appendChild(link);
    }
    return card;
  }

  // Download parallelo (WebTransport o Range HTTP). Se fallisce, ripiega sul link nativo.
  // Il link nativo parte solo se il file è ancora condiviso: altrimenti il browser aprirebbe un 404.
  function bindFastDownload(link, file) {
    const fast = window.__droplinkFastDl;
    const useFast = fast && fast.eligible(file.size);
    link.addEventListener('click', function (ev) {
      ev.preventDefault();
      if (link.dataset.busy === '1') return;
      link.dataset.busy = '1';
      const label = link.querySelector('.file-card__dl-label');
      (useFast ? fast.download(file, authToken, function (bytes) {
        label.textContent = Math.floor(bytes / file.size * 100) + '%';
      }) : fetch('/files' + (authToken ? '?token=' + encodeURIComponent(authToken) : '')).then(function (r) { return r.json(); }).then(function (d) {
        const shared = (Array.isArray(d) ? d : (d.files || [])).some(function (f) { return f.id === file.id; });
        throw new Error(shared ? 'native' : 'HTTP 404');
      })).catch(function (e) {
        if (e && e.message === 'HTTP 404') { link.dataset.busy = '0'; refresh(true); return; }
        const a = document.createElement('a');
        a.href = link.href;
        a.download = file.name;
        a.click();
      }).finally(function () {
        link.dataset.busy = '0';
        applyDom(link);
      });
    });
  }

  async function showDownloadMode() {
    showPanel(downloadSection, 'EYEBROW_SHARE');
    hideResult();

    try {
      let url = '/files';
      if (authToken) url += '?token=' + encodeURIComponent(authToken);
      const res = await fetch(url);
      if (!res.ok) { showError('NF_DESC'); return; }

      const data = await res.json();
      const files = Array.isArray(data) ? data : (data.files || []);
      const zipOnly = Array.isArray(data) ? false : (data.zip_only === true);

      if (files.length === 0) {
        showPanel(emptySection, 'EYEBROW_WAITING');
        return;
      }

      const totalBytes = files.reduce(function (s, f) { return s + (f.size || 0); }, 0);
      setShare({ fileCount: files.length, totalSizeFmt: formatSize(totalBytes) });
      if (downloadBadge) downloadBadge.textContent = String(files.length);

      downloadList.innerHTML = '';
      if (zipOnly) {
        files.forEach(function (f) {
          downloadList.appendChild(buildFileCard({ name: f.name, size: f.size, id: null }));
        });
      } else {
        files.forEach(function (f) {
          downloadList.appendChild(buildFileCard(f));
        });
      }

      if (downloadAllBtn) {
        if (files.length > 1 || zipOnly) {
          let zipHref = '/download/all';
          if (authToken) zipHref += '?token=' + encodeURIComponent(authToken);
          downloadAllBtn.href = zipHref;
          downloadAllBtn.setAttribute('download', 'DropLink.zip');
          downloadAllBtn.hidden = false;
        } else {
          downloadAllBtn.hidden = true;
        }
      }

      applyDom(downloadSection);
      const modeEl = document.getElementById('transport-mode');
      if (modeEl && window.__droplinkFastDl) {
        window.__droplinkFastDl.mode(authToken).then(function (m) { modeEl.textContent = m; modeEl.hidden = false; });
      }
      if (window.__droplinkIcons) window.__droplinkIcons.mount(downloadList);
      if (window.__droplinkMarquee) window.__droplinkMarquee.refresh(downloadList);
    } catch (e) {
      showError('NF_DESC');
    }
  }

  // ── upload ───────────────────────────────────────────────────

  function showUploadMode() {
    showPanel(uploadSection, 'EYEBROW_SHARE');
    hideResult();
    setupUpload();
  }

  // Errori di upload che non si ritentano: il messaggio è quello della causa.
  const UPLOAD_ERROR_KEY = {
    403: 'ERR_RECEIVING_DISABLED',
    507: 'ERR_DISK_FULL',
    413: 'ERR_TOO_LARGE',
    410: 'ERR_FILE_UNAVAILABLE'
  };

  function setupUpload() {
    const zone = document.getElementById('drop-zone');
    const input = document.getElementById('file-input');
    const list = document.getElementById('file-list');
    const btn = document.getElementById('upload-btn');
    const progC = document.getElementById('progress-container');
    const progF = document.getElementById('progress-fill');
    const progT = document.getElementById('progress-text');

    if (zone.dataset.bound === '1') return;
    zone.dataset.bound = '1';

    zone.addEventListener('click', function () { input.click(); });
    zone.addEventListener('dragover', function (e) { e.preventDefault(); zone.classList.add('dragover'); });
    zone.addEventListener('dragleave', function () { zone.classList.remove('dragover'); });
    zone.addEventListener('drop', function (e) {
      e.preventDefault();
      zone.classList.remove('dragover');
      handleFiles(e.dataTransfer.files);
    });
    input.addEventListener('change', function () { handleFiles(input.files); });

    document.addEventListener('click', function (e) {
      const tgt = e.target;
      if (tgt && tgt.id === 'browse-link') {
        e.preventDefault();
        e.stopPropagation();
        input.click();
      }
    });

    function handleFiles(files) {
      selectedFiles = Array.from(files);
      if (!selectedFiles.length) return;
      renderSelected();
      hideResult();
    }

    function renderSelected() {
      list.innerHTML = '';
      if (!selectedFiles.length) {
        list.hidden = true;
        btn.hidden = true;
        zone.classList.remove('is-filled');
        return;
      }
      zone.classList.add('is-filled');
      list.hidden = false;
      btn.hidden = false;
      selectedFiles.forEach(function (f, idx) {
        const ext = getExt(f.name);
        const row = document.createElement('div');
        row.className = 'file-item';

        const iconWrap = document.createElement('div');
        iconWrap.className = 'file-item__icon-wrap';

        const iconHost = document.createElement('span');
        iconHost.className = 'file-card__icon';
        iconHost.setAttribute('data-file-icon', '');
        iconHost.setAttribute('data-ext', ext);

        const removeBtn = document.createElement('button');
        removeBtn.type = 'button';
        removeBtn.className = 'file-item__remove';
        removeBtn.setAttribute('aria-label', 'Remove ' + f.name);
        removeBtn.innerHTML =
          '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" ' +
          'stroke-linecap="round" stroke-linejoin="round" width="12" height="12" aria-hidden="true">' +
          '<line x1="6" y1="6" x2="18" y2="18"/>' +
          '<line x1="18" y1="6" x2="6" y2="18"/></svg>';

        iconWrap.appendChild(iconHost);
        iconWrap.appendChild(removeBtn);

        const nameEl = document.createElement('span');
        nameEl.className = 'name';
        nameEl.textContent = f.name;
        const sizeEl = document.createElement('span');
        sizeEl.className = 'size';
        sizeEl.textContent = formatSize(f.size);

        removeBtn.addEventListener('click', function (ev) {
          ev.stopPropagation();
          selectedFiles.splice(idx, 1);
          renderSelected();
        });

        row.appendChild(iconWrap);
        row.appendChild(nameEl);
        row.appendChild(sizeEl);
        list.appendChild(row);
      });

      if (window.__droplinkIcons) window.__droplinkIcons.mount(list);
    }

    btn.addEventListener('click', function () {
      if (!selectedFiles.length) return;

      btn.disabled = true;
      progC.hidden = false;
      hideResult();

      const files = selectedFiles.slice();
      const totalFiles = files.length;
      const totalSizeBytes = files.reduce(function (s, f) { return s + f.size; }, 0);
      let completedBytes = 0;
      const completedFiles = [];
      let currentIndex = 0;

      // ASCII: finisce nell'header X-File-Id, che non accetta caratteri fuori da ISO-8859-1.
      function makeFileId(f) { return encodeURIComponent(f.name) + '-' + f.size + '-' + f.lastModified; }

      function updateProgress(loaded, offset) {
        const overallPct = Math.min(100, Math.round(
          (completedBytes + offset + loaded) / Math.max(1, totalSizeBytes) * 100
        ));
        progF.style.width = overallPct + '%';
        progT.textContent = t('LAN_UPLOAD_PROGRESS', { pct: overallPct });
      }

      function uploadNext() {
        if (currentIndex >= totalFiles) {
          result.hidden = false;
          result.className = 'result success';
          result.textContent = t('LAN_UPLOAD_DONE');
          btn.disabled = false;
          setTimeout(function () {
            progC.hidden = true;
            progF.style.width = '0%';
            list.hidden = true;
            list.innerHTML = '';
            btn.hidden = true;
            zone.classList.remove('is-filled');
            selectedFiles = [];
          }, 2000);
          return;
        }

        const file = files[currentIndex];
        const fileId = makeFileId(file);
        let retries = 0;
        let lastStatus = 0;
        const maxRetries = 5;

        function attemptUpload() {
          if (retries > 0) {
            progT.textContent = t('LAN_UPLOAD_RETRYING', {
              cur: currentIndex + 1,
              total: totalFiles,
              attempt: retries,
              max: maxRetries
            });
          }
          let statusUrl = '/upload/status?file_id=' + encodeURIComponent(fileId);
          if (authToken) statusUrl += '&token=' + encodeURIComponent(authToken);

          fetch(statusUrl).then(function (res) {
            if (res.ok) return res.json();
            return { bytes_received: 0 };
          }).then(function (statusData) {
            sendFile(statusData.bytes_received || 0);
          }).catch(function () {
            retryOrFail();
          });
        }

        function sendFile(offset) {
          const blob = offset > 0 ? file.slice(offset) : file;
          const xhr = new XMLHttpRequest();

          xhr.upload.addEventListener('progress', function (e) {
            if (e.lengthComputable) updateProgress(e.loaded, offset);
          });

          xhr.onload = function () {
            if (xhr.status === 200) {
              try {
                const data = JSON.parse(xhr.responseText);
                completedFiles.push(data.file || file.name);
              } catch (e) {
                completedFiles.push(file.name);
              }
              completedBytes += (file.size - offset);
              retries = 0;
              currentIndex++;
              uploadNext();
            } else if (xhr.status === 401) {
              result.hidden = false;
              result.className = 'result error';
              result.textContent = t('PW_ERROR');
              btn.disabled = false;
            } else if (UPLOAD_ERROR_KEY[xhr.status]) {
              uploadFailed(UPLOAD_ERROR_KEY[xhr.status]);
            } else {
              lastStatus = xhr.status;
              retryOrFail();
            }
          };
          xhr.onerror = retryOrFail;

          let url = '/upload/raw';
          if (authToken) url += '?token=' + encodeURIComponent(authToken);
          xhr.open('PUT', url);
          xhr.setRequestHeader('X-Filename', encodeURIComponent(file.name));
          xhr.setRequestHeader('X-File-Id', fileId);
          xhr.setRequestHeader('X-File-Size', String(file.size));
          xhr.setRequestHeader('X-Upload-Offset', String(offset));
          xhr.setRequestHeader('X-Total-Files', String(totalFiles));
          xhr.setRequestHeader('X-Session-Total-Bytes', String(totalSizeBytes));
          xhr.setRequestHeader('Content-Type', 'application/octet-stream');
          xhr.send(blob);
        }

        function retryOrFail() {
          retries++;
          if (retries <= maxRetries) {
            progT.textContent = t('LAN_UPLOAD_RETRYING', {
              cur: currentIndex + 1,
              total: totalFiles,
              attempt: retries,
              max: maxRetries
            });
            setTimeout(attemptUpload, 3000);
          } else {
            uploadFailed(lastStatus === 429 ? 'ERR_RATE_LIMITED' : 'LAN_UPLOAD_FAILED');
          }
        }

        function uploadFailed(key) {
          result.hidden = false;
          result.className = 'result error';
          result.textContent = t(key);
          btn.disabled = false;
          setTimeout(function () { progC.hidden = true; progF.style.width = '0%'; }, 2000);
        }

        attemptUpload();
      }

      uploadNext();
    });
  }

  // La condivisione può cambiare con la pagina aperta: tornando sulla scheda la lista si rilegge,
  // e un file sparito avvisa invece di aprire una pagina 404. Non durante un download o un invio.
  function refresh(gone) {
    if (downloadSection.hidden && emptySection.hidden) return;
    if (document.querySelector('[data-busy="1"]')) return;
    init().then(function () { if (gone) showError('FILE_GONE'); });
  }
  document.addEventListener('visibilitychange', function () { if (!document.hidden) refresh(false); });

  // ── start ────────────────────────────────────────────────────

  if (window.__droplink) {
    init();
  } else {
    document.addEventListener('droplink:i18n-ready', init, { once: true });
  }
})();
