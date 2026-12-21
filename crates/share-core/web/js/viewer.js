// viewer.js - full-screen preview for images, media, text, PDF, docs and archives.
window.SN = window.SN || {};

SN.viewer = (function () {
  let current = null;
  let siblings = [];
  let index = 0;
  let cleanups = [];
  let zoom = null;
  let controller = null;

  const overlay = () => document.getElementById('viewer');
  const body = () => document.getElementById('viewer-body');
  const strip = () => document.getElementById('viewer-strip');

  function rootId() {
    return (SN.state.root() || {}).id;
  }

  function cleanup() {
    cleanups.forEach((fn) => {
      try { fn(); } catch (_) {}
    });
    cleanups = [];
    zoom = null;
    if (controller) controller.abort();
    controller = null;
  }

  function open(entry, entries) {
    siblings = (entries || SN.state.data.entries).filter((item) => item.kind === 'file');
    index = siblings.findIndex((item) => item.path === entry.path);
    if (index < 0) {
      siblings = [entry];
      index = 0;
    }
    history.pushState({ snViewer: true }, '', location.hash);
    show(entry);
    overlay().classList.remove('hidden');
    document.body.classList.add('viewing');
  }

  function close(fromPop) {
    if (!fromPop && history.state && history.state.snViewer) {
      history.back();
      return;
    }
    cleanup();
    if (SN.archive) SN.archive.reset();
    overlay().classList.add('hidden');
    document.body.classList.remove('viewing');
    body().innerHTML = '';
    strip().innerHTML = '';
    strip().hidden = true;
    current = null;
  }

  function step(delta) {
    if (siblings.length < 2) return;
    index = (index + delta + siblings.length) % siblings.length;
    show(siblings[index]);
  }

  function updateHeader(entry) {
    document.getElementById('viewer-name').textContent = entry.name;
    const bits = [];
    if (entry.size) bits.push(SN.bytes(entry.size));
    if (entry.mime) bits.push(entry.mime);
    if (entry.modified) bits.push(SN.date(entry.modified));
    document.getElementById('viewer-meta').textContent = bits.join(' · ');
    const prev = document.getElementById('viewer-prev');
    const next = document.getElementById('viewer-next');
    prev.hidden = siblings.length < 2;
    next.hidden = siblings.length < 2;
    const download = document.getElementById('viewer-download');
    download.onclick = () => {
      const anchor = document.createElement('a');
      anchor.href = SN.api.rawUrl(rootId(), entry.path, true);
      anchor.download = entry.name;
      anchor.click();
    };
    document.getElementById('viewer-open').onclick = () =>
      window.open(SN.api.rawUrl(rootId(), entry.path, false), '_blank');
  }

  function show(entry) {
    cleanup();
    if (SN.archive) SN.archive.reset();
    SN.state.data.archive = null;
    strip().hidden = true;
    strip().innerHTML = '';
    current = entry;
    updateHeader(entry);
    SN.state.pushRecent(entry);
    const kind = entry.preview || 'other';
    const host = body();
    host.className = 'viewer-body kind-' + kind;
    host.innerHTML = '<div class="viewer-loading"><span class="spinner"></span><p>' + SN.t('viewer.loading') + '</p></div>';
    switch (kind) {
      case 'image': return showImage(entry, host);
      case 'video':
      case 'audio': return showMedia(entry, host);
      case 'pdf': return showPdf(entry, host);
      case 'text':
      case 'markdown':
      case 'code':
      case 'json':
      case 'csv': return showText(entry, host, kind);
      case 'document': return showDocument(entry, host);
      case 'archive': return SN.archive.open(entry, host);
      default: return showOther(entry, host);
    }
  }

  // --- images ----------------------------------------------------------
  function showImage(entry, host) {
    host.innerHTML =
      '<div class="image-tools">' +
        '<button class="icon-btn" data-zoom="in">' + SN.icon('plus') + '</button>' +
        '<button class="icon-btn" data-zoom="out">' + SN.icon('close') + '</button>' +
        '<button class="icon-btn" data-zoom="reset">' + SN.icon('refresh') + '</button>' +
      '</div>' +
      '<div class="image-stage"><img class="image" alt="" draggable="false"></div>';
    const stage = host.querySelector('.image-stage');
    const image = host.querySelector('.image');
    image.src = SN.api.rawUrl(rootId(), entry.path, false);
    image.alt = entry.name;
    image.addEventListener('load', () => stage.classList.add('ready'));
    image.addEventListener('error', () => {
      stage.innerHTML = '<p class="muted">' + SN.t('viewer.error') + '</p>';
    });
    zoom = SN.gestures.zoomable(stage, { target: image, max: 10 });
    host.querySelectorAll('[data-zoom]').forEach((button) => {
      button.addEventListener('click', () => {
        const action = button.dataset.zoom;
        if (action === 'in') zoom.zoomIn();
        else if (action === 'out') zoom.zoomOut();
        else zoom.reset();
      });
    });
    SN.gestures.swipe(stage, {
      ignore: () => zoom && zoom.scale > 1.01,
      onLeft: () => step(1),
      onRight: () => step(-1),
    });
    if (siblings.some((item) => item.preview === 'image')) renderStrip('image');
  }

  function renderStrip(kind) {
    const items = siblings.filter((item) => item.preview === kind).slice(0, 40);
    if (items.length < 2) return;
    const host = strip();
    host.hidden = false;
    host.innerHTML = items
      .map(
        (item) =>
          '<button class="strip-item' + (current && item.path === current.path ? ' active' : '') +
          '" data-path="' + SN.escape(item.path) + '"><img loading="lazy" src="' +
          SN.escape(SN.api.thumbUrl(rootId(), item.path, 96)) + '" alt=""></button>'
      )
      .join('');
    host.querySelectorAll('.strip-item').forEach((button) => {
      button.addEventListener('click', () => {
        const target = siblings.find((item) => item.path === button.dataset.path);
        if (target) {
          index = siblings.indexOf(target);
          show(target);
        }
      });
    });
  }

  // --- media -----------------------------------------------------------
  function showMedia(entry, host) {
    host.innerHTML = '';
    const media = siblings.filter((item) => item.playable);
    const stem = entry.name.replace(/\.[^.]+$/, '').toLowerCase();
    const subtitle = siblings.find(
      (item) =>
        item.kind === 'file' &&
        item.path.toLowerCase().endsWith('.vtt') &&
        item.name.replace(/\.[^.]+$/, '').toLowerCase() === stem
    );
    const player = SN.player.mount(
      host,
      entry,
      media,
      media.indexOf(entry),
      subtitle ? SN.api.rawUrl(rootId(), subtitle.path, false) : null
    );
    cleanups.push(() => player.destroy());
    player.play();
  }

  // --- pdf -------------------------------------------------------------
  function showPdf(entry, host) {
    host.innerHTML =
      '<iframe class="pdf-frame" title="PDF" src="' +
      SN.escape(SN.api.rawUrl(rootId(), entry.path, false)) +
      '"></iframe>';
  }

  // --- text ------------------------------------------------------------
  async function fetchText(entry, limit) {
    controller = new AbortController();
    const response = await fetch(SN.api.rawUrl(rootId(), entry.path, false), {
      credentials: 'same-origin',
      headers: { Range: 'bytes=0-' + ((limit || 2 * 1024 * 1024) - 1) },
      signal: controller.signal,
    });
    if (!response.ok && response.status !== 206) throw new Error('HTTP ' + response.status);
    return response.text();
  }

  async function showText(entry, host, kind) {
    try {
      const text = await fetchText(entry);
      if (!current || current.path !== entry.path) return;
      let html = '';
      if (kind === 'markdown') html = '<article class="markdown">' + renderMarkdown(text) + '</article>';
      else if (kind === 'json') html = '<pre class="code-block">' + SN.escape(prettyJson(text)) + '</pre>';
      else if (kind === 'csv') html = renderCsv(text);
      else html = renderCode(text);
      host.innerHTML = textTools(entry) + '<div class="text-wrap">' + html + '</div>';
      bindTextTools(host, text);
    } catch (error) {
      if (error.name === 'AbortError') return;
      host.innerHTML = '<p class="muted pad">' + SN.t('viewer.error') + '</p>';
    }
  }

  function textTools(entry) {
    return (
      '<div class="text-tools">' +
        '<button class="chip-btn" data-text="copy">' + SN.icon('file') + ' ' + SN.t('action.copy') + '</button>' +
        '<a class="chip-btn" href="' + SN.escape(SN.api.rawUrl(rootId(), entry.path, true)) + '" download>' +
          SN.icon('download') + ' ' + SN.t('action.download') + '</a>' +
      '</div>'
    );
  }

  function bindTextTools(host, text) {
    const copy = host.querySelector('[data-text="copy"]');
    if (copy) {
      copy.addEventListener('click', async () => {
        if (await SN.copy(text)) SN.toast(SN.t('copied'));
      });
    }
  }

  function prettyJson(text) {
    try { return JSON.stringify(JSON.parse(text), null, 2); }
    catch (_) { return text; }
  }

  function renderCode(text) {
    const lines = text.replace(/\r/g, '').split('\n');
    const shown = lines.slice(0, 4000);
    const truncated = lines.length > shown.length;
    return (
      '<pre class="code-block numbered">' +
      shown.map((line) => '<span class="line">' + SN.escape(line) + '</span>').join('') +
      '</pre>' +
      (truncated ? '<p class="muted pad">' + SN.t('viewer.truncated') + '</p>' : '')
    );
  }

  function renderCsv(text) {
    const rows = parseCsv(text).slice(0, 1000);
    if (!rows.length) return '<p class="muted pad">' + SN.t('empty.folder') + '</p>';
    return (
      '<div class="table-wrap"><table class="csv">' +
      rows
        .map(
          (row, index) =>
            '<tr>' +
            row
              .slice(0, 60)
              .map((cell) => '<' + (index === 0 ? 'th' : 'td') + '>' + SN.escape(cell) + '</' + (index === 0 ? 'th' : 'td') + '>')
              .join('') +
            '</tr>'
        )
        .join('') +
      '</table></div>'
    );
  }

  function parseCsv(text) {
    const rows = [];
    let row = [];
    let cell = '';
    let quoted = false;
    for (let i = 0; i < text.length && rows.length < 1000; i++) {
      const char = text[i];
      if (quoted) {
        if (char === '"') {
          if (text[i + 1] === '"') { cell += '"'; i++; }
          else quoted = false;
        } else cell += char;
      } else if (char === '"') quoted = true;
      else if (char === ',' || char === ';' || char === '\t') { row.push(cell); cell = ''; }
      else if (char === '\n') { row.push(cell); rows.push(row); row = []; cell = ''; }
      else if (char !== '\r') cell += char;
    }
    row.push(cell);
    if (row.some((value) => value.length)) rows.push(row);
    return rows;
  }

  function renderMarkdown(text) {
    const lines = SN.escape(text.replace(/\r/g, '')).split('\n');
    const out = [];
    let inCode = false;
    let list = null;
    const closeList = () => {
      if (list) { out.push('</' + list + '>'); list = null; }
    };
    const inline = (line) =>
      line
        .replace(/`([^`]+)`/g, '<code>$1</code>')
        .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
        .replace(/(^|[^*])\*([^*]+)\*/g, '$1<em>$2</em>')
        .replace(/~~([^~]+)~~/g, '<del>$1</del>')
        .replace(/\[([^\]]+)\]\(([^)]+)\)/g, (_, label, href) => {
          const safe = /^(https?:\/\/|\/|#|mailto:)/i.test(href) ? href : '#';
          return '<a href="' + safe + '" target="_blank" rel="noopener">' + label + '</a>';
        });
    for (const line of lines) {
      if (/^```/.test(line)) {
        closeList();
        out.push(inCode ? '</code></pre>' : '<pre class="md-code"><code>');
        inCode = !inCode;
        continue;
      }
      if (inCode) { out.push(line + '\n'); continue; }
      if (/^\s*$/.test(line)) { closeList(); continue; }
      const heading = line.match(/^(#{1,6})\s+(.*)$/);
      if (heading) {
        closeList();
        const level = heading[1].length;
        out.push('<h' + level + '>' + inline(heading[2]) + '</h' + level + '>');
        continue;
      }
      if (/^\s*([-*_])\1{2,}\s*$/.test(line)) { closeList(); out.push('<hr>'); continue; }
      const quote = line.match(/^&gt;\s?(.*)$/);
      if (quote) { closeList(); out.push('<blockquote>' + inline(quote[1]) + '</blockquote>'); continue; }
      const ordered = line.match(/^\s*\d+\.\s+(.*)$/);
      const bullet = line.match(/^\s*[-*+]\s+(.*)$/);
      if (ordered || bullet) {
        const tag = ordered ? 'ol' : 'ul';
        if (list !== tag) { closeList(); out.push('<' + tag + '>'); list = tag; }
        out.push('<li>' + inline((ordered || bullet)[1]) + '</li>');
        continue;
      }
      closeList();
      out.push('<p>' + inline(line) + '</p>');
    }
    closeList();
    if (inCode) out.push('</code></pre>');
    return out.join('\n');
  }

  // --- documents & others ---------------------------------------------
  async function showDocument(entry, host) {
    try {
      const preview = await SN.api.doc(rootId(), entry.path);
      host.innerHTML =
        '<div class="text-tools"><span class="chip">' + SN.escape(preview.kind) + '</span>' +
        '<a class="chip-btn" href="' + SN.escape(SN.api.rawUrl(rootId(), entry.path, true)) + '" download>' +
        SN.icon('download') + ' ' + SN.t('action.download') + '</a></div>' +
        '<pre class="doc-text">' + SN.escape(preview.text) + '</pre>' +
        (preview.truncated ? '<p class="muted pad">' + SN.t('viewer.truncated') + '</p>' : '');
    } catch (error) {
      host.innerHTML = '<p class="muted pad">' + SN.t('viewer.error') + '</p>';
    }
  }

  function showOther(entry, host) {
    const visual = SN.fileVisual(entry);
    host.innerHTML =
      '<div class="other-card">' +
        '<span class="file-ico big ' + visual.tone + '">' + SN.icon(visual.icon) + '</span>' +
        '<h2>' + SN.escape(entry.name) + '</h2>' +
        '<p class="muted">' + SN.bytes(entry.size) + (entry.mime ? ' · ' + SN.escape(entry.mime) : '') + '</p>' +
        '<p class="muted">' + SN.t('viewer.noPreview') + '</p>' +
        '<a class="primary-btn" href="' + SN.escape(SN.api.rawUrl(rootId(), entry.path, true)) + '" download>' +
          SN.icon('download') + ' ' + SN.t('action.download') + '</a>' +
      '</div>';
  }

  function onKey(event) {
    if (overlay().classList.contains('hidden')) return;
    if (event.target && /INPUT|TEXTAREA|SELECT/.test(event.target.tagName)) return;
    if (event.key === 'Escape') { event.preventDefault(); close(); }
    else if (!body().querySelector('.media')) {
      if (event.key === 'ArrowRight') step(-1);
      else if (event.key === 'ArrowLeft') step(1);
    }
  }
  document.addEventListener('keydown', onKey);

  document.getElementById('viewer-close').addEventListener('click', () => close());
  document.getElementById('viewer-prev').addEventListener('click', () => step(-1));
  document.getElementById('viewer-next').addEventListener('click', () => step(1));

  return { open, close, show, step, updateHeader };
})();
