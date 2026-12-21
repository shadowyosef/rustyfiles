// archive.js - browsing and streaming entries inside ZIP/TAR/GZ/7Z files.
window.SN = window.SN || {};

SN.archive = (function () {
  let state = null;

  function rootId() {
    return (SN.state.root() || {}).id;
  }

  function reset() {
    state = null;
    SN.state.data.archive = null;
  }

  async function open(entry, host) {
    SN.state.data.archive = { entry: entry.path };
    state = { entry, host, entries: [], prefix: '', listing: null, password: '' };
    host.innerHTML =
      '<div class="viewer-loading"><span class="spinner"></span><p>' + SN.t('viewer.loading') + '</p></div>';
    try {
      state.listing = await SN.api.archive(rootId(), entry.path, '');
    } catch (error) {
      // Most likely an encrypted archive: ask once, then retry.
      const password = await SN.dialog({
        title: SN.t('archive.password'),
        text: error.message,
        input: true,
        value: '',
      });
      if (password === false) {
        host.innerHTML = '<p class="muted pad">' + SN.escape(error.message) + '</p>';
        return;
      }
      state.password = password;
      try {
        state.listing = await SN.api.archive(rootId(), entry.path, state.password);
      } catch (retry) {
        host.innerHTML = '<p class="muted pad">' + SN.escape(retry.message) + '</p>';
        return;
      }
    }
    state.entries = state.listing.entries;
    render();
  }

  function children() {
    const prefix = state.prefix;
    const out = [];
    const seen = new Set();
    for (const item of state.entries) {
      const full = item.name;
      if (!full) continue;
      if (prefix && !full.startsWith(prefix + '/')) continue;
      const rest = prefix ? full.slice(prefix.length + 1) : full;
      if (!rest) continue;
      const parts = rest.split('/');
      const head = parts[0];
      const childPath = prefix ? prefix + '/' + head : head;
      if (parts.length > 1) {
        if (!seen.has(childPath)) {
          seen.add(childPath);
          out.push({ name: head, path: childPath, kind: 'dir', size: 0, preview: 'folder' });
        }
      } else {
        out.push({ ...item, name: head, path: childPath });
      }
    }
    return out.sort((a, b) => {
      if (a.kind !== b.kind) return a.kind === 'dir' ? -1 : 1;
      return a.name.localeCompare(b.name, undefined, { numeric: true });
    });
  }

  function crumbs() {
    const parts = state.prefix ? state.prefix.split('/') : [];
    let accumulated = '';
    return (
      '<button class="crumb" data-crumb="">' + SN.escape(state.entry.name) + '</button>' +
      parts
        .map((part) => {
          accumulated = accumulated ? accumulated + '/' + part : part;
          return '<span class="crumb-sep">/</span><button class="crumb" data-crumb="' +
            SN.escape(accumulated) + '">' + SN.escape(part) + '</button>';
        })
        .join('')
    );
  }

  function toolbar() {
    const listing = state.listing || {};
    return (
      '<div class="archive-bar">' +
        '<div class="archive-crumbs">' + crumbs() + '</div>' +
        '<span class="muted small">' + (listing.file_count || 0) + ' ' + SN.t('archive.files') +
          ' · ' + SN.bytes(listing.total_size || 0) + '</span>' +
        '<a class="chip-btn" href="' + SN.escape(SN.api.rawUrl(rootId(), state.entry.path, true)) + '" download>' +
          SN.icon('download') + ' ' + SN.t('action.download') + '</a>' +
        '<button class="chip-btn" data-archive-pass>' + SN.icon('lock') + ' ' +
          (state.password ? '•••' : SN.t('archive.password')) + '</button>' +
        '<button class="chip-btn" data-extract>' + SN.icon('archive') + ' ' +
          SN.t('archive.extract') + '</button>' +
      '</div>'
    );
  }

  function render() {
    if (!state) return;
    const items = children();
    state.host.innerHTML =
      toolbar() +
      '<div class="archive-list">' +
      (items.length
        ? items
            .map((item) => {
              const visual = SN.fileVisual(item);
              return (
                '<button class="archive-row" data-path="' + SN.escape(item.path) + '" data-kind="' + item.kind + '">' +
                  '<span class="file-ico ' + visual.tone + '">' + SN.icon(visual.icon) + '</span>' +
                  '<span class="archive-name">' + SN.escape(item.name) + '</span>' +
                  '<span class="archive-size muted">' + (item.kind === 'dir' ? '' : SN.bytes(item.size)) + '</span>' +
                '</button>'
              );
            })
            .join('')
        : '<p class="muted pad">' + SN.t('empty.folder') + '</p>') +
      '</div>' +
      (state.listing && state.listing.truncated
        ? '<p class="muted pad small">' + SN.t('viewer.truncated') + '</p>'
        : '');
    state.host.querySelectorAll('[data-crumb]').forEach((button) => {
      button.addEventListener('click', () => {
        state.prefix = button.dataset.crumb;
        render();
      });
    });
    const extract = state.host.querySelector('[data-extract]');
    if (extract) {
      extract.addEventListener('click', async () => {
        const dest = await SN.browser.folderPicker(SN.state.data.path);
        if (dest === false) return;
        try {
          const reply = await SN.api.extractArchive(rootId(), state.entry.path, dest);
          SN.toast(reply.files + ' ' + SN.t('archive.extracted'));
        } catch (error) {
          SN.toast(error.message, 'error');
        }
      });
    }
    const passwordButton = state.host.querySelector('[data-archive-pass]');
    if (passwordButton) {
      passwordButton.addEventListener('click', async () => {
        const password = await SN.dialog({
          title: SN.t('archive.password'),
          input: true,
          value: state.password || '',
        });
        if (password === false) return;
        state.password = password;
        render();
      });
    }
    state.host.querySelectorAll('.archive-row').forEach((row) => {
      row.addEventListener('click', () => {
        const path = row.dataset.path;
        if (row.dataset.kind === 'dir') {
          state.prefix = path;
          render();
        } else {
          const item = state.entries.find(
            (entry) => entry.raw === path || entry.name === path
          );
          if (item) preview(item);
        }
      });
    });
  }

  function entryUrl(item) {
    return SN.api.archiveRawUrl(rootId(), state.entry.path, item.raw, state.password);
  }

  function backBar() {
    return (
      '<div class="archive-bar">' +
        '<button class="chip-btn" data-back>' + SN.icon('chevronRight') + ' ' + SN.t('archive.back') + '</button>' +
        '<span class="muted small">' + SN.t('archive.noSeek') + '</span>' +
      '</div>'
    );
  }

  function bindBack() {
    const back = state.host.querySelector('[data-back]');
    if (back) back.addEventListener('click', render);
  }

  async function readCapped(response, limit) {
    const reader = response.body.getReader();
    const decoder = new TextDecoder();
    let text = '';
    let received = 0;
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      received += value.length;
      text += decoder.decode(value, { stream: true });
      if (received > limit) {
        await reader.cancel();
        text += '\n…';
        break;
      }
    }
    return text;
  }

  function preview(item) {
    const host = state.host;
    const url = entryUrl(item);
    const kind = item.preview || 'other';
    if (kind === 'image') {
      host.innerHTML = backBar() + '<div class="image-stage ready"><img class="image" src="' +
        SN.escape(url) + '" alt=""></div>';
      bindBack();
    } else if (kind === 'video' || kind === 'audio') {
      host.innerHTML = backBar() + '<div class="archive-media-wrap">' +
        (kind === 'video'
          ? '<video class="media" controls autoplay playsinline src="' + SN.escape(url) + '"></video>'
          : '<audio class="media" controls autoplay src="' + SN.escape(url) + '"></audio>') +
        '</div>';
      bindBack();
    } else if (kind === 'pdf') {
      host.innerHTML = backBar() + '<iframe class="pdf-frame" src="' + SN.escape(url) + '"></iframe>';
      bindBack();
    } else if (['text', 'code', 'markdown', 'json', 'csv'].includes(kind)) {
      host.innerHTML = backBar() + '<div class="viewer-loading"><span class="spinner"></span></div>';
      fetch(url, { credentials: 'same-origin' })
        .then((response) => readCapped(response, 1024 * 1024))
        .then((text) => {
          if (!state) return;
          host.innerHTML = backBar() + '<pre class="code-block">' + SN.escape(text) + '</pre>';
          bindBack();
        })
        .catch(() => {
          if (!state) return;
          host.innerHTML = backBar() + '<p class="muted pad">' + SN.t('viewer.error') + '</p>';
          bindBack();
        });
    } else {
      host.innerHTML =
        backBar() +
        '<div class="other-card"><span class="file-ico big tone-file">' + SN.icon('file') + '</span>' +
        '<h2>' + SN.escape(item.name) + '</h2>' +
        '<p class="muted">' + SN.bytes(item.size) + '</p>' +
        '<a class="primary-btn" href="' + SN.escape(url) + '" download="' + SN.escape(item.name) + '">' +
        SN.icon('download') + ' ' + SN.t('action.download') + '</a></div>';
      bindBack();
    }
  }

  return { open, reset, preview };
})();
