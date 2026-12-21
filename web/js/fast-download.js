(function () {
  'use strict';

  const MiB = 1024 * 1024;
  const GiB = 1024 * MiB;
  // Dimensione minima per il download veloce (byte).
  const MIN_SIZE = 16 * MiB;
  // Dimensione massima: il file si accumula in memoria (Blob). Sopra, e su
  // touch, si usa il download nativo del browser, che si vede e si riprende.
  const MAX_BLOB_SIZE = 2 * GiB;
  // Pezzi in parallelo, uno per connessione o stream. Il core serve al massimo
  // 5 download insieme e conta un solo trasferimento finché una connessione resta aperta.
  const PIECES = 4;
  // Soglia di flush dei chunk in Blob (sink a Blob).
  const FLUSH_BYTES = 32 * MiB;
  const MAX_RETRIES = 3;
  const RETRY_DELAY_MS = 1000;
  // 429 = semaforo del core pieno (link nativi o ZIP aperti): attesa senza consumare tentativi.
  const MAX_BUSY_WAITS = 60;
  const REVOKE_DELAY_MS = 60000;

  let modePromise = null;
  let wtSession = null;
  // Un download veloce alla volta: i 4 pezzi di un file restano aperti insieme e
  // non superano il semaforo da 5 del core.
  let queue = Promise.resolve();

  function sleep(ms) {
    return new Promise((resolve) => setTimeout(resolve, ms));
  }

  async function detectMode(token) {
    if (window.isSecureContext && typeof WebTransport === 'function') {
      let wt = null;
      try {
        wt = new WebTransport(location.origin + '/wt' + tokenQuery(token));
        wt.closed.catch(() => {});
        await wt.ready;
        wtSession = wt;
        return 'QUIC';
      } catch (e) {
        if (wt) wt.close();
      }
    }
    return location.protocol === 'https:' ? 'HTTPS' : 'HTTP';
  }

  function tokenQuery(token) {
    return token ? '?token=' + encodeURIComponent(token) : '';
  }

  // Il risultato viene calcolato una sola volta: chiamarla dopo l'eventuale password.
  function mode(token) {
    if (!modePromise) modePromise = detectMode(token);
    return modePromise;
  }

  function eligible(size) {
    return size >= MIN_SIZE && size <= MAX_BLOB_SIZE && !window.matchMedia('(pointer: coarse)').matches;
  }

  function makePiece(a, b) {
    return { a: a, b: b, len: b - a + 1, got: 0, blobs: [], pending: [], pendingBytes: 0 };
  }

  function makePieces(size) {
    const pieces = [];
    const step = Math.ceil(size / PIECES);
    for (let a = 0; a < size; a += step) {
      pieces.push(makePiece(a, Math.min(a + step, size) - 1));
    }
    return pieces;
  }

  function flushPiece(p) {
    if (p.pending.length === 0) return;
    p.blobs.push(new Blob(p.pending));
    p.pending = [];
    p.pendingBytes = 0;
  }

  function blobSink() {
    return {
      write: (p, pos, data) => {
        p.pending.push(data);
        p.pendingBytes += data.length;
        if (p.pendingBytes >= FLUSH_BYTES) flushPiece(p);
      },
      finish: (job) => {
        job.pieces.forEach(flushPiece);
        const parts = [];
        job.pieces.forEach((p) => parts.push(...p.blobs));
        const blob = new Blob(parts, { type: 'application/octet-stream' });
        const url = URL.createObjectURL(blob);
        const a = document.createElement('a');
        a.href = url;
        a.download = job.file.name;
        document.body.appendChild(a);
        a.click();
        a.remove();
        setTimeout(() => URL.revokeObjectURL(url), REVOKE_DELAY_MS);
      },
    };
  }

  async function openWt(job, start, end) {
    const s = await wtSession.createBidirectionalStream();
    // Il token viaggia nella query della sessione, non qui.
    const req = { file_id: job.file.id, offset: start, len: end - start + 1 };
    const w = s.writable.getWriter();
    await w.write(new TextEncoder().encode(JSON.stringify(req) + '\n'));
    await w.close();
    return s.readable.getReader();
  }

  async function pump(job, p, reader) {
    for (;;) {
      if (job.failed) throw new Error('download annullato');
      const { done, value } = await reader.read();
      if (done) break;
      if (p.got + value.length > p.len) throw new Error('risposta oltre la lunghezza del pezzo');
      await job.sink.write(p, p.a + p.got, value);
      p.got += value.length;
      job.total += value.length;
      if (job.onProgress) job.onProgress(job.total);
    }
    if (p.got !== p.len) throw new Error('pezzo incompleto');
  }

  async function fetchOnce(job, p) {
    if (p.got === p.len) return;
    const start = p.a + p.got;
    let reader;
    if (job.mode === 'QUIC') {
      reader = await openWt(job, start, p.b);
    } else {
      const res = await fetch('/download/' + encodeURIComponent(job.file.id) + tokenQuery(job.token), {
        headers: { Range: 'bytes=' + start + '-' + p.b },
        cache: 'no-store',
      });
      if (res.status !== 206 || !res.body) {
        if (res.body) res.body.cancel().catch(() => {});
        const err = new Error('HTTP ' + res.status);
        err.busy = res.status === 429;
        throw err;
      }
      reader = res.body.getReader();
    }
    try {
      await pump(job, p, reader);
    } catch (e) {
      // Chiude la connessione o lo stream prima di riprovare: libera il permesso del core.
      reader.cancel().catch(() => {});
      throw e;
    }
  }

  // Ritenta il pezzo riprendendo dall'offset già ricevuto.
  async function fetchPiece(job, p) {
    let attempt = 0;
    let busyWaits = 0;
    for (;;) {
      try {
        await fetchOnce(job, p);
        return;
      } catch (e) {
        // 404 (HTTP o reset dello stream QUIC): il file non è più condiviso, ritentare non serve.
        if (e.streamErrorCode === 404) throw new Error('HTTP 404');
        const busy = e.busy || e.streamErrorCode === 429;
        if (job.failed || e.message === 'HTTP 404' || (busy ? ++busyWaits > MAX_BUSY_WAITS : ++attempt > MAX_RETRIES)) throw e;
        await sleep(RETRY_DELAY_MS);
      }
    }
  }

  function download(file, token, onProgress) {
    const turn = queue.then(() => run(file, token, onProgress));
    queue = turn.catch(() => {});
    return turn;
  }

  async function run(file, token, onProgress) {
    const m = await mode(token);
    const job = {
      file: file,
      token: token || null,
      onProgress: onProgress,
      mode: m,
      total: 0,
      pieces: makePieces(file.size),
      sink: blobSink(),
      failed: false,
    };
    try {
      await Promise.all(job.pieces.map((p) => fetchPiece(job, p)));
      await job.sink.finish(job);
    } catch (e) {
      job.failed = true;
      throw e;
    }
  }

  window.__droplinkFastDl = {
    mode: mode,
    eligible: eligible,
    download: download,
  };
})();
