// upload.js - drag & drop, folders, camera, paste and resumable uploads.
window.SN = window.SN || {};

SN.upload = (function () {
  const CHUNK = 4 * 1024 * 1024;
  const queue = [];
  let running = false;

  function rootId() {
    return (SN.state.root() || {}).id;
  }

  function enqueue(items, targetDir) {
    const dir = targetDir == null ? SN.state.data.path : targetDir;
    for (const item of items) {
      const file = item.file || item;
      if (!file) continue;
      const relative = item.path || file.webkitRelativePath || file.name;
      queue.push({
        id: Math.random().toString(36).slice(2),
        file,
        dir,
        rel: relative,
        name: relative.split('/').pop(),
        size: file.size,
        sent: 0,
        status: 'queued',
        error: '',
        session: null,
        abort: null,
      });
    }
    render();
    if (queue.length) document.getElementById('upload-panel').classList.remove('hidden');
    pump();
  }

  async function pump() {
    if (running) return;
    const job = queue.find((item) => item.status === 'queued');
    if (!job) return;
    running = true;
    try {
      await uploadOne(job);
    } catch (error) {
      job.status = 'failed';
      job.error = error.message || String(error);
      SN.toast(SN.t('upload.failed') + ': ' + job.name, 'error');
      render();
    } finally {
      running = false;
      pump();
    }
  }

  async function uploadOne(job) {
    job.status = 'uploading';
    render();
    const conflict = document.getElementById('upload-conflict')?.value || 'rename';
    const parts = job.rel.split('/');
    const name = parts.pop();
    const subDir = [job.dir, ...parts].filter(Boolean).join('/');
    if (parts.length) await SN.api.mkdir(rootId(), subDir).catch(() => {});

    if (job.size > CHUNK) {
      let attempt = 0;
      while (attempt < 4) {
        try {
          if (!job.session) {
            job.session = await SN.api.uploadInit(rootId(), subDir, name, job.size, conflict);
          }
          while (job.session.offset < job.size) {
            if (job.status === 'paused') return;
            const end = Math.min(job.size, job.session.offset + CHUNK);
            const controller = new AbortController();
            job.abort = controller;
            const reply = await SN.api.uploadChunk(
              job.session.id,
              job.session.offset,
              job.file.slice(job.session.offset, end),
              controller.signal
            );
            job.abort = null;
            job.session.offset = reply.offset;
            job.sent = job.session.offset;
            render();
          }
          await SN.api.uploadComplete(job.session.id);
          break;
        } catch (error) {
          job.abort = null;
          if (error.name === 'AbortError') return;
          attempt += 1;
          if (attempt >= 4) throw error;
          const match = /offset mismatch: (\d+)/.exec(error.message || '');
          if (match && job.session) job.session.offset = Number(match[1]);
          else job.session = null;
          await new Promise((resolve) => setTimeout(resolve, 600 * attempt));
        }
      }
    } else {
      const controller = new AbortController();
      job.abort = controller;
      try {
        await SN.api.uploadRaw(rootId(), subDir, name, job.file, conflict, controller.signal);
      } catch (error) {
        if (error.name === 'AbortError') return;
        throw error;
      } finally {
        job.abort = null;
      }
      job.sent = job.size;
    }
    job.status = 'done';
    render();
    if (job.dir === SN.state.data.path) SN.browser.reload();
  }

  function render() {
    const host = document.getElementById('upload-list');
    if (!host) return;
    host.innerHTML = queue
      .slice(-50)
      .reverse()
      .map((job) => {
        const pct = job.size ? Math.round((job.sent / job.size) * 100) : job.status === 'done' ? 100 : 0;
        return (
          '<div class="upload-row ' + job.status + '">' +
            '<div class="upload-top"><span class="upload-name">' + SN.escape(job.rel) + '</span>' +
            '<span class="upload-pct">' +
              (job.status === 'failed'
                ? SN.escape(job.error)
                : job.status === 'done'
                  ? SN.icon('check')
                  : pct + '%') +
            '</span>' +
            (job.status === 'done' || job.status === 'failed'
              ? ''
              : '<button class="icon-btn small upload-toggle" data-upload-toggle="' + job.id + '">' +
                SN.icon(job.status === 'paused' ? 'play' : 'pause') + '</button>') +
            '</div>' +
            '<div class="upload-bar"><span style="width:' + pct + '%"></span></div>' +
          '</div>'
        );
      })
      .join('');
  }

  /// Pauses a running upload (keeping its resumable offset) or resumes it.
  function toggle(id) {
    const job = queue.find((item) => item.id === id);
    if (!job) return;
    if (job.status === 'uploading' || job.status === 'queued') {
      job.status = 'paused';
      job.sent = job.session ? job.session.offset : 0;
      if (job.abort) job.abort.abort();
    } else if (job.status === 'paused') {
      job.status = 'queued';
      pump();
    }
    render();
  }

  // --- drag & drop with folder support ---------------------------------
  function readEntry(entry, prefix, out) {
    return new Promise((resolve) => {
      if (entry.isFile) {
        entry.file(
          (file) => {
            out.push({ file, path: prefix + file.name });
            resolve();
          },
          () => resolve()
        );
      } else if (entry.isDirectory) {
        const reader = entry.createReader();
        const base = prefix + entry.name + '/';
        const readBatch = () => {
          reader.readEntries(
            (batch) => {
              if (!batch.length) return resolve();
              Promise.all(Array.from(batch).map((child) => readEntry(child, base, out))).then(readBatch);
            },
            () => resolve()
          );
        };
        readBatch();
      } else resolve();
    });
  }

  async function fromDataTransfer(dataTransfer) {
    const out = [];
    const items = Array.from(dataTransfer.items || []);
    const entries = items
      .map((item) => (item.webkitGetAsEntry ? item.webkitGetAsEntry() : null))
      .filter(Boolean);
    if (entries.length) {
      await Promise.all(entries.map((entry) => readEntry(entry, '', out)));
      if (out.length) return out;
    }
    return Array.from(dataTransfer.files || []).map((file) => ({ file, path: file.name }));
  }

  function wireDropZone() {
    const zone = document.getElementById('drop-zone');
    let depth = 0;
    const hasFiles = (event) =>
      event.dataTransfer && Array.from(event.dataTransfer.types || []).includes('Files');
    window.addEventListener('dragenter', (event) => {
      if (!hasFiles(event)) return;
      event.preventDefault();
      depth += 1;
      zone.hidden = false;
    });
    window.addEventListener('dragover', (event) => {
      if (!hasFiles(event)) return;
      event.preventDefault();
    });
    window.addEventListener('dragleave', (event) => {
      if (!hasFiles(event)) return;
      depth = Math.max(0, depth - 1);
      if (!depth) zone.hidden = true;
    });
    window.addEventListener('drop', async (event) => {
      if (!hasFiles(event)) return;
      event.preventDefault();
      depth = 0;
      zone.hidden = true;
      const items = await fromDataTransfer(event.dataTransfer);
      if (items.length) enqueue(items);
    });
  }

  function wireInputs() {
    const files = document.getElementById('file-picker');
    const folder = document.getElementById('folder-picker');
    const camera = document.getElementById('camera-picker');
    files.addEventListener('change', () => {
      enqueue(Array.from(files.files || []));
      files.value = '';
    });
    folder.addEventListener('change', () => {
      enqueue(Array.from(folder.files || []));
      folder.value = '';
    });
    camera.addEventListener('change', () => {
      enqueue(Array.from(camera.files || []));
      camera.value = '';
    });
    document.getElementById('upload-list').addEventListener('click', (event) => {
      const button = event.target.closest('[data-upload-toggle]');
      if (button) toggle(button.dataset.uploadToggle);
    });
    document.getElementById('upload-close').addEventListener('click', () => {
      document.getElementById('upload-panel').classList.add('hidden');
      for (let i = queue.length - 1; i >= 0; i--) {
        if (queue[i].status === 'done' || queue[i].status === 'failed') queue.splice(i, 1);
      }
      render();
    });
    document.addEventListener('paste', (event) => {
      const clipboard = event.clipboardData;
      if (!clipboard) return;
      const files = Array.from(clipboard.files || []);
      if (files.length) { enqueue(files); return; }
      const text = clipboard.getData('text/plain');
      if (text) {
        const file = new File([text], 'clipboard-' + new Date().toISOString().slice(0, 19).replaceAll(':', '-') + '.txt', { type: 'text/plain' });
        enqueue([file]);
      }
    });
  }

  function init() {
    wireDropZone();
    wireInputs();
  }

  return { init, enqueue, queue };
})();
