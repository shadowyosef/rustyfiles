// browser.js - file listing, breadcrumbs, roots, selection and menus.
window.SN = window.SN || {};

SN.browser = (function () {
  let observer = null;
  let lastIndex = -1;
  let crumbsExpanded = false;
  let suppressClick = false;
  let homeResults = null;
  let searchToken = 0;

  const st = () => SN.state.data;
  const rootId = () => (SN.state.root() || {}).id;

  function init() {
    const listing = document.getElementById('listing');
    listing.addEventListener('click', onEntryClick);
    listing.addEventListener('change', onEntryChange);
    listing.addEventListener('contextmenu', onEntryContext);
    SN.gestures.longPress(listing, (event) => {
      const card = event.target.closest('.entry');
      if (!card) return;
      suppressClick = true;
      SN.state.toggleSelect(card.dataset.path);
      renderEntries();
      renderSelection();
    });
    listing.addEventListener('keydown', onEntryKey);
    listing.addEventListener('dragstart', onDragStart);
    listing.addEventListener('dragend', onDragEnd);
    listing.addEventListener('dragover', onDragOver);
    listing.addEventListener('dragleave', onDragLeave);
    listing.addEventListener('drop', onDrop);

    document.getElementById('sel-clear').addEventListener('click', () => {
      SN.state.clearSelection();
      renderEntries();
      renderSelection();
    });
    document.getElementById('sel-download').addEventListener('click', () => {
      download(Array.from(st().selection));
    });
    document.getElementById('sel-rename').addEventListener('click', () => {
      const paths = Array.from(st().selection);
      if (paths.length === 1) renamePath(paths[0]);
    });
    document.getElementById('sel-delete').addEventListener('click', () => {
      deletePaths(Array.from(st().selection));
    });
  }

  async function load(rootIdValue, path) {
    const state = st();
    state.rootId = rootIdValue;
    state.path = path || '';
    state.mode = 'browse';
    state.query = '';
    state.searchHits = null;
    state.selection.clear();
    crumbsExpanded = false;
    homeResults = null;
    document.getElementById('listing').classList.remove('home');
    document.getElementById('search').value = '';
    document.getElementById('search-clear').hidden = true;
    const listing = document.getElementById('listing');
    listing.innerHTML = skeleton();
    document.getElementById('empty').hidden = true;
    document.getElementById('empty').querySelector('p').textContent = SN.t('empty.folder');
    try {
      const reply = await SN.api.list(rootIdValue, path || '', 0, 1000);
      state.listing = reply;
      state.entries = reply.entries;
      render();
      const rootInfo = state.roots.find((item) => item.id === rootIdValue);
      const banner = document.getElementById('banner');
      if (rootInfo && rootInfo.remote) {
        banner.hidden = false;
        banner.className = 'banner saf';
        banner.textContent = SN.t('banner.saf');
      } else if (banner.classList.contains('saf')) {
        banner.hidden = true;
      }
      if (state.pendingOpen) {
        const target = state.entries.find((entry) => entry.path === state.pendingOpen);
        state.pendingOpen = null;
        if (target) open(target);
      }
    } catch (error) {
      listing.innerHTML = '';
      if (error.status === 404 && state.roots.length) {
        SN.state.navigate(state.roots[0].id, '', true);
        return;
      }
      banner(error.message, 'error');
    }
  }

  function reload() {
    const state = st();
    if (state.mode === 'home') return showHome();
    if (state.mode === 'search' && state.query) return search(state.query);
    if (state.mode === 'recent') return showRecent();
    if (state.mode === 'sessions') return showSessions();
    return load(state.rootId, state.path);
  }

  function render() {
    renderRoots();
    renderCrumbs();
    if (st().mode === 'home') renderHome();
    else renderEntries();
    renderStatus();
    renderSelection();
    document.title = 'Shadow Share · ' + (st().path || (SN.state.root() || {}).label || '');
  }

  // --- home: the drive / storage list -----------------------------------
  function showHome() {
    const state = st();
    state.mode = 'home';
    state.rootId = null;
    state.path = '';
    state.entries = [];
    state.listing = null;
    state.selection.clear();
    homeResults = null;
    searchToken += 1;
    document.getElementById('search').value = '';
    document.getElementById('search-clear').hidden = true;
    render();
  }

  function rootCard(root) {
    const drive = root.kind === 'drive';
    const storage = root.kind === 'storage';
    const saf = root.kind === 'saf';
    const kindLabel = drive
      ? SN.t('home.drive')
      : storage
        ? SN.t('home.storage')
        : saf
          ? 'SAF'
          : SN.t('home.folder');
    const space = root.total
      ? ' · ' + SN.bytes(root.free) + ' ' + SN.t('home.free')
      : '';
    return (
      '<button class="root-card" data-root="' + SN.escape(root.id) + '">' +
        '<span class="root-card-ico">' + SN.icon(drive ? 'drive' : storage ? 'devices' : saf ? 'link' : 'folder') + '</span>' +
        '<span class="root-card-name">' + SN.escape(root.label) + '</span>' +
        '<span class="root-card-meta">' + kindLabel + space + '</span>' +
      '</button>'
    );
  }

  function renderHome() {
    const host = document.getElementById('listing');
    host.classList.add('home');
    document.getElementById('empty').hidden = true;
    const session = st().session || {};
    let body = '';
    if (homeResults) {
      body = renderHomeResults();
    } else {
      body =
        '<div class="home-grid">' + st().roots.map(rootCard).join('') + '</div>';
    }
    host.innerHTML =
      '<div class="home-head"><h1>' + SN.escape(session.name || 'Shadow Share') + '</h1>' +
      '<p class="muted">' + SN.t('home.pick') + '</p></div>' + body;
    host.querySelectorAll('[data-root]:not([data-path])').forEach((button) =>
      button.addEventListener('click', () => SN.state.navigate(button.dataset.root, ''))
    );
    host.querySelectorAll('.search-hit').forEach((row) => {
      row.addEventListener('click', () => {
        const rootId = row.dataset.root;
        const path = row.dataset.path;
        if (row.dataset.kind === 'dir') {
          SN.state.navigate(rootId, path);
        } else {
          st().pendingOpen = path;
          SN.state.navigate(rootId, parentOf(path));
        }
      });
    });
  }

  function renderHomeResults() {
    if (homeResults.loading) {
      return '<div class="viewer-loading"><span class="spinner"></span><p>' +
        SN.t('banner.searching') + '</p></div>';
    }
    const rows = [];
    for (const group of homeResults.groups) {
      for (const hit of group.reply.hits) {
        rows.push({ ...hit, rootId: group.root.id, rootLabel: group.root.label });
      }
    }
    const head =
      '<div class="results-head"><span>' + SN.t('search.results') + ' “' +
      SN.escape(homeResults.query) + '”</span><span class="muted">' + rows.length + '</span>' +
      (homeResults.indexing
        ? '<span class="muted small"><span class="spinner tiny"></span> ' + SN.t('status.indexing') + '</span>'
        : '') + '</div>';
    if (!rows.length) {
      return head + '<p class="muted pad">' + SN.t('empty.search') + '</p>';
    }
    return (
      head +
      '<div class="archive-list">' +
      rows
        .map((hit) => {
          const visual = SN.fileVisual({
            preview: hit.kind === 'dir' ? 'folder' : SN.previewOf(hit.name),
          });
          return (
            '<button class="archive-row search-hit" data-root="' + SN.escape(hit.rootId) +
            '" data-path="' + SN.escape(hit.path) + '" data-kind="' + hit.kind + '">' +
            '<span class="file-ico ' + visual.tone + '">' + SN.icon(visual.icon) + '</span>' +
            '<span class="archive-name">' + SN.escape(hit.name) + '</span>' +
            '<span class="archive-size muted">' + SN.escape(hit.rootLabel) + ' · ' +
            SN.escape(parentOf(hit.path) || '/') + '</span></button>'
          );
        })
        .join('') +
      '</div>'
    );
  }

  async function globalSearch(text) {
    const token = ++searchToken;
    const roots = st().roots;
    homeResults = { query: text, groups: [], loading: true, indexing: false };
    renderHome();
    const settled = await Promise.all(
      roots.map(async (root) => {
        try {
          const reply = await SN.api.search(root.id, text);
          return { root, reply };
        } catch (error) {
          return { root, error: error.message };
        }
      })
    );
    if (token !== searchToken || st().mode !== 'home') return;
    const groups = settled.filter((item) => item.reply);
    homeResults = {
      query: text,
      groups,
      loading: false,
      indexing: groups.some((item) => item.reply.indexing),
    };
    renderHome();
    if (homeResults.indexing) {
      setTimeout(() => {
        if (token === searchToken && st().mode === 'home') globalSearch(text);
      }, 1800);
    }
  }

  const treeState = { expanded: {}, children: {} };

  async function toggleTree(rootId, path) {
    const key = rootId + ':' + path;
    if (treeState.expanded[key]) {
      treeState.expanded[key] = false;
      renderRoots();
      return;
    }
    treeState.expanded[key] = true;
    if (!treeState.children[key]) {
      try {
        const res = await SN.api.list(rootId, path);
        treeState.children[key] = (res.entries || []).filter((e) => e.kind === 'dir');
      } catch (_) {
        treeState.children[key] = [];
      }
    }
    renderRoots();
  }

  function renderTreeNode(rootId, path, label, depth) {
    const key = rootId + ':' + path;
    const isOpen = !!treeState.expanded[key];
    const active = rootId === st().rootId && path === (st().path || '');
    const indent = depth * 14;
    let html =
      '<div class="tree-node" style="padding-inline-start:' + indent + 'px">' +
      '<button class="tree-toggle" data-tree-toggle="' + SN.escape(key) +
      '" data-tree-root="' + SN.escape(rootId) + '" data-tree-path="' + SN.escape(path) + '">' +
      (isOpen ? '▾' : '▸') + '</button>' +
      '<button class="root-item' + (active ? ' active' : '') +
      '" data-nav-root="' + SN.escape(rootId) + '" data-nav-path="' + SN.escape(path) + '">' +
      SN.icon('folder') + '<span>' + SN.escape(label) + '</span></button></div>';
    if (isOpen && treeState.children[key]) {
      html += '<div class="tree-children">' +
        treeState.children[key]
          .map((c) => renderTreeNode(rootId, c.path, c.name, depth + 1))
          .join('') +
        '</div>';
    }
    return html;
  }

  function renderRoots() {
    const host = document.getElementById('roots');
    host.innerHTML = st().roots
      .map((root) => renderTreeNode(root.id, '', root.label, 0))
      .join('');
    host.querySelectorAll('[data-tree-toggle]').forEach((btn) => {
      btn.addEventListener('click', (e) => {
        e.stopPropagation();
        toggleTree(btn.dataset.treeRoot, btn.dataset.treePath);
      });
    });
    host.querySelectorAll('[data-nav-root]').forEach((button) => {
      button.addEventListener('click', () => SN.state.navigate(button.dataset.navRoot, button.dataset.navPath));
    });

    const favoritesSection = document.getElementById('favorites-section');
    const favorites = document.getElementById('favorites');
    favoritesSection.hidden = !st().favorites.length;
    favorites.innerHTML = st().favorites
      .map(
        (item) =>
          '<button class="root-item fav-item" data-fav-root="' + SN.escape(item.rootId) +
          '" data-fav-path="' + SN.escape(item.path) + '" data-fav-kind="' + item.kind + '">' +
          SN.icon(item.kind === 'dir' ? 'folder' : 'file') +
          '<span>' + SN.escape(item.name) + '</span></button>'
      )
      .join('');
    favorites.querySelectorAll('.fav-item').forEach((button) => {
      button.addEventListener('click', () => {
        if (button.dataset.favKind === 'dir') {
          SN.state.navigate(button.dataset.favRoot, button.dataset.favPath);
        } else {
          st().pendingOpen = button.dataset.favPath;
          SN.state.navigate(button.dataset.favRoot, parentOf(button.dataset.favPath));
        }
      });
    });
  }

  function renderCrumbs() {
    const host = document.getElementById('crumbs');
    const root = SN.state.root();
    if (st().mode === 'home') {
      const session = st().session || {};
      host.innerHTML = '<span class="crumb home-static">' + SN.icon('home') +
        '<span>' + SN.escape(session.name || 'Shadow Share') + '</span></span>';
      return;
    }
    if (!root) { host.innerHTML = ''; return; }
    const parts = st().path ? st().path.split('/') : [];
    const collapse = parts.length > 4 && !crumbsExpanded;
    const shown = collapse ? [parts[0], '…', parts[parts.length - 2], parts[parts.length - 1]] : parts;
    let html = '<button class="crumb home" data-path="" title="' + SN.escape(root.label) + '">' +
      SN.icon('home') + '<span>' + SN.escape(root.label) + '</span></button>';
    let accumulated = '';
    shown.forEach((part) => {
      if (part === '…') {
        html += '<span class="crumb-sep">/</span><button class="crumb empty" data-expand="">…</button>';
        accumulated = parts[0];
        return;
      }
      accumulated = accumulated ? accumulated + '/' + part : part;
      html += '<span class="crumb-sep">/</span><button class="crumb" data-path="' +
        SN.escape(accumulated) + '">' + SN.escape(part) + '</button>';
    });
    host.innerHTML = html;
    host.querySelectorAll('[data-path]').forEach((button) => {
      button.addEventListener('click', () => SN.state.navigate(st().rootId, button.dataset.path));
    });
    const expand = host.querySelector('[data-expand]');
    if (expand) expand.addEventListener('click', () => { crumbsExpanded = true; renderCrumbs(); });
  }

  function items() {
    if (st().mode === 'search' && st().searchHits) {
      return st().searchHits.hits.map((hit) => ({
        ...hit,
        preview: hit.kind === 'dir' ? 'folder' : SN.previewOf(hit.name),
        mime: '',
      }));
    }
    if (st().mode === 'browse') return SN.state.sorted(st().entries);
    return [];
  }

  function skeleton() {
    return Array.from({ length: 8 })
      .map(() => '<div class="entry skeleton"><div class="entry-thumb"></div><div class="entry-body"><div class="sk-line"></div><div class="sk-line short"></div></div></div>')
      .join('');
  }

  function card(entry) {
    const isDir = entry.kind === 'dir';
    const visual = SN.fileVisual(entry);
    const selected = st().selection.has(entry.path);
    const thumb =
      !isDir && entry.preview === 'image'
        ? '<img class="thumb" loading="lazy" alt="" src="' + SN.escape(SN.api.thumbUrl(rootId(), entry.path, 256)) + '">'
        : '';
    return (
      '<div class="entry' + (selected ? ' selected' : '') + '" data-path="' + SN.escape(entry.path) +
        '" data-kind="' + entry.kind + '" tabindex="0" role="button" draggable="true">' +
        '<div class="entry-thumb ' + visual.tone + '">' + thumb +
          '<span class="file-ico">' + SN.icon(visual.icon) + '</span>' +
          (!isDir && entry.playable ? '<span class="badge play">' + SN.icon('play') + '</span>' : '') +
          (!isDir && entry.ext ? '<span class="badge ext">' + SN.escape(entry.ext) + '</span>' : '') +
        '</div>' +
        '<div class="entry-body">' +
          '<div class="entry-name" title="' + SN.escape(entry.name) + '">' + SN.escape(entry.name) + '</div>' +
          '<div class="entry-meta">' +
            (isDir ? '' : SN.bytes(entry.size)) +
            (entry.modified ? (isDir ? '' : ' · ') + SN.date(entry.modified) : '') +
          '</div>' +
          (st().mode === 'search' ? '<div class="entry-path">' + SN.escape(parentOf(entry.path) || '/') + '</div>' : '') +
        '</div>' +
        '<label class="entry-check" title="select"><input type="checkbox"' + (selected ? ' checked' : '') + '></label>' +
      '</div>'
    );
  }

  function renderEntries() {
    const listing = document.getElementById('listing');
    const list = items();
    if (!list.length && st().mode === 'browse') {
      listing.innerHTML = '';
      document.getElementById('empty').hidden = false;
      return;
    }
    document.getElementById('empty').hidden = true;
    let html = '';
    if (st().mode === 'search') {
      html += '<div class="results-head"><span>' + SN.t('search.results') + ' “' + SN.escape(st().query) + '”</span>' +
        '<span class="muted">' + (st().searchHits ? st().searchHits.total : 0) + '</span>' +
        (st().searchHits && st().searchHits.indexing ? '<span class="muted small"><span class="spinner tiny"></span> ' + SN.t('status.indexing') + '</span>' : '') +
        '</div>';
    }
    html += list.map(card).join('');
    if (st().mode === 'browse' && st().listing && st().listing.has_more) {
      html += '<div id="load-more" class="load-more"><span class="spinner"></span></div>';
    }
    listing.innerHTML = html;
    listing.querySelectorAll('img.thumb').forEach((image) =>
      image.addEventListener('error', () => image.remove(), { once: true })
    );
    observeLoadMore();
  }

  function observeLoadMore() {
    if (observer) { observer.disconnect(); observer = null; }
    const sentinel = document.getElementById('load-more');
    if (!sentinel) return;
    observer = new IntersectionObserver((entries) => {
      if (entries.some((entry) => entry.isIntersecting)) loadMore();
    }, { rootMargin: '400px' });
    observer.observe(sentinel);
  }

  async function loadMore() {
    const state = st();
    if (!state.listing || !state.listing.has_more || state.loadingMore) return;
    state.loadingMore = true;
    try {
      const reply = await SN.api.list(state.rootId, state.path, state.entries.length, 1000);
      state.entries = state.entries.concat(reply.entries);
      state.listing.has_more = reply.has_more;
      renderEntries();
      renderStatus();
    } catch (_) { /* keep what we have */ }
    state.loadingMore = false;
  }

  function renderStatus() {
    const line = document.getElementById('status-line');
    if (st().mode === 'home') {
      line.textContent = st().roots.length + ' ' + SN.t('home.locations');
      return;
    }
    const count =
      st().mode === 'search'
        ? (st().searchHits ? st().searchHits.hits.length : 0)
        : st().entries.length;
    const parts = [];
    if (st().mode !== 'recent' && st().mode !== 'sessions') {
      parts.push(count + ' ' + SN.t('status.items'));
    }
    if (st().selection.size) parts.push(st().selection.size + ' ' + SN.t('status.selected'));
    if (st().mode === 'search' && st().searchHits && st().searchHits.truncated) {
      parts.push(SN.t('viewer.truncated'));
    }
    line.textContent = parts.join(' · ');
  }

  function renderSelection() {
    const bar = document.getElementById('selection-bar');
    const count = st().selection.size;
    bar.hidden = count === 0;
    document.body.classList.toggle('has-selection', count > 0);
    document.getElementById('selection-count').textContent = count + ' ' + SN.t('status.selected');
  }

  function onEntryKey(event) {
    const card = event.target.closest('.entry');
    if (!card || card.classList.contains('skeleton')) return;
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      openByPath(card.dataset.path);
      return;
    }
    if (!event.key.startsWith('Arrow')) return;
    const cards = Array.from(document.querySelectorAll('#listing .entry'));
    const index = cards.indexOf(card);
    if (index < 0) return;
    const step = event.key === 'ArrowDown' || event.key === 'ArrowRight' ? 1 : -1;
    const next = cards[Math.max(0, Math.min(cards.length - 1, index + step))];
    if (next) {
      event.preventDefault();
      next.focus();
      next.scrollIntoView({ block: 'nearest' });
    }
  }

  // --- moving entries by dragging onto a folder ------------------------
  function draggable(event) {
    return (
      st().mode === 'browse' &&
      event.dataTransfer &&
      event.target.closest('.entry') &&
      !event.target.closest('.entry').classList.contains('skeleton')
    );
  }

  function onDragStart(event) {
    if (!draggable(event)) return;
    const card = event.target.closest('.entry');
    const path = card.dataset.path;
    const paths = st().selection.has(path) ? Array.from(st().selection) : [path];
    event.dataTransfer.setData('application/x-sn-paths', JSON.stringify(paths));
    event.dataTransfer.setData('text/plain', paths.join('\n'));
    event.dataTransfer.effectAllowed = 'move';
    card.classList.add('dragging');
  }

  function onDragEnd(event) {
    const card = event.target.closest('.entry');
    if (card) card.classList.remove('dragging');
    document
      .querySelectorAll('.entry.drop-target')
      .forEach((element) => element.classList.remove('drop-target'));
  }

  function onDragOver(event) {
    if (st().mode !== 'browse') return;
    const types = Array.from(event.dataTransfer ? event.dataTransfer.types : []);
    if (!types.includes('application/x-sn-paths')) return;
    const card = event.target.closest('.entry[data-kind="dir"]');
    if (!card) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = 'move';
    document
      .querySelectorAll('.entry.drop-target')
      .forEach((element) => element !== card && element.classList.remove('drop-target'));
    card.classList.add('drop-target');
  }

  function onDragLeave(event) {
    const card = event.target.closest('.entry');
    if (card) card.classList.remove('drop-target');
  }

  function onDrop(event) {
    const card = event.target.closest('.entry[data-kind="dir"]');
    document
      .querySelectorAll('.entry.drop-target')
      .forEach((element) => element.classList.remove('drop-target'));
    if (!card) return;
    const raw = event.dataTransfer.getData('application/x-sn-paths');
    if (!raw) return;
    event.preventDefault();
    event.stopPropagation();
    let paths = [];
    try {
      paths = JSON.parse(raw);
    } catch (_) {
      return;
    }
    movePaths(paths, card.dataset.path);
  }

  async function movePaths(paths, targetDir) {
    if (!paths || !paths.length) return;
    const target = (targetDir || '').trim().replace(/^\/+|\/+$/g, '');
    const movable = paths.filter((path) => path !== target && !target.startsWith(path + '/'));
    if (movable.length !== paths.length) SN.toast(SN.t('move.same'), 'error');
    let moved = 0;
    for (const path of movable) {
      const name = path.split('/').pop();
      const to = target ? target + '/' + name : name;
      if (to === path) continue;
      try {
        await SN.api.rename(rootId(), path, to, false);
        moved += 1;
      } catch (error) {
        SN.toast(error.message, 'error');
      }
    }
    st().selection.clear();
    if (moved) SN.toast(moved + ' ' + SN.t('move.done'));
    reload();
  }

  async function promptMove(paths) {
    const target = await folderPicker(st().path);
    if (target === false) return;
    movePaths(paths, target);
  }

  /// In-app folder chooser, so nobody has to type a path.
  function folderPicker(startPath) {
    return new Promise((resolve) => {
      const box = document.getElementById('picker');
      const crumbs = document.getElementById('picker-crumbs');
      const list = document.getElementById('picker-list');
      const ok = document.getElementById('picker-ok');
      const cancel = document.getElementById('picker-cancel');
      let current = startPath || '';
      let settled = false;
      const finish = (value) => {
        if (settled) return;
        settled = true;
        box.classList.add('hidden');
        resolve(value);
      };
      const render = async () => {
        const parts = current.split('/').filter(Boolean);
        crumbs.innerHTML =
          '<button class="crumb" data-path="">' + SN.icon('home') + '</button>' +
          parts
            .map((part, index) => {
              const path = parts.slice(0, index + 1).join('/');
              return '<span class="crumb-sep">/</span><button class="crumb" data-path="' +
                SN.escape(path) + '">' + SN.escape(part) + '</button>';
            })
            .join('');
        crumbs.querySelectorAll('[data-path]').forEach((button) => {
          button.onclick = () => {
            current = button.dataset.path;
            render();
          };
        });
        list.innerHTML = '<div class="viewer-loading"><span class="spinner tiny"></span></div>';
        try {
          const reply = await SN.api.list(SN.state.data.rootId, current, 0, 2000);
          const dirs = reply.entries.filter((entry) => entry.kind === 'dir');
          list.innerHTML =
            (current
              ? '<button class="archive-row" data-up="1"><span class="file-ico tone-folder">' +
                SN.icon('up') + '</span><span class="archive-name">..</span></button>'
              : '') +
            (dirs.length
              ? dirs
                  .map(
                    (entry) =>
                      '<button class="archive-row" data-dir="' + SN.escape(entry.name) +
                      '"><span class="file-ico tone-folder">' + SN.icon('folder') +
                      '</span><span class="archive-name">' + SN.escape(entry.name) +
                      '</span></button>'
                  )
                  .join('')
              : '<p class="muted pad small">' + SN.t('empty.folder') + '</p>');
          list.querySelectorAll('[data-dir]').forEach((button) => {
            button.onclick = () => {
              current = current ? current + '/' + button.dataset.dir : button.dataset.dir;
              render();
            };
          });
          const up = list.querySelector('[data-up]');
          if (up) {
            up.onclick = () => {
              current = parentOf(current);
              render();
            };
          }
        } catch (error) {
          list.innerHTML = '<p class="muted pad small">' + SN.escape(error.message) + '</p>';
        }
      };
      ok.onclick = () => finish(current);
      cancel.onclick = () => finish(false);
      const newName = document.getElementById('picker-new-name');
      const newBtn = document.getElementById('picker-new-btn');
      newBtn.onclick = async () => {
        const name = newName.value.trim();
        if (!name) return;
        const path = current ? current + '/' + name : name;
        try {
          await SN.api.mkdir(SN.state.data.rootId, path);
          newName.value = '';
          current = path;
          render();
        } catch (error) {
          SN.toast(error.message, 'error');
        }
      };
      box.classList.remove('hidden');
      render();
    });
  }

  /// Writes the folder tree into a directory picked with the File System
  /// Access API (Chrome/Edge on a secure context).
  async function downloadFolder(entry) {
    if (!window.showDirectoryPicker) {
      SN.toast(SN.t('folder.unsupported'), 'error');
      return;
    }
    let handle;
    try {
      handle = await window.showDirectoryPicker({ mode: 'readwrite' });
    } catch (_) {
      return; // the user cancelled
    }
    try {
      await copyTree(handle, entry.path);
      SN.toast(SN.t('folder.done'));
    } catch (error) {
      SN.toast(error.message, 'error');
    }
  }

  async function copyTree(handle, rel) {
    let offset = 0;
    for (;;) {
      const listing = await SN.api.list(rootId(), rel, offset, 1000);
      for (const item of listing.entries) {
        if (item.kind === 'dir') {
          const sub = await handle.getDirectoryHandle(item.name, { create: true });
          await copyTree(sub, item.path);
          continue;
        }
        const file = await handle.getFileHandle(item.name, { create: true });
        const writable = await file.createWritable();
        try {
          const response = await fetch(SN.api.rawUrl(rootId(), item.path, false));
          if (!response.ok) throw new Error('HTTP ' + response.status);
          if (response.body && response.body.pipeTo) {
            await response.body.pipeTo(writable);
          } else {
            await writable.write(await response.blob());
            await writable.close();
          }
        } catch (error) {
          await writable.abort().catch(() => {});
          throw error;
        }
      }
      if (!listing.has_more) break;
      offset += listing.entries.length;
    }
  }

  async function promptCopy(paths) {
    const target = await folderPicker(st().path);
    if (target === false) return;
    let copied = 0;
    for (const path of paths) {
      const name = path.split('/').pop();
      const to = target ? target + '/' + name : name;
      try {
        await SN.api.copy(rootId(), path, to, false);
        copied += 1;
      } catch (error) {
        SN.toast(error.message, 'error');
      }
    }
    if (copied) SN.toast(copied + ' ' + SN.t('move.done'));
    reload();
  }

  /// Re-reads the open folder and re-renders only when something changed.
  async function refreshIfChanged() {
    const state = st();
    if (state.mode !== 'browse' || !state.rootId || document.hidden) return;
    if (state.selection.size || state.query) return;
    if (!document.getElementById('viewer').classList.contains('hidden')) return;
    const reply = await SN.api.list(state.rootId, state.path, 0, 1000).catch(() => null);
    if (!reply || st() !== state || state.mode !== 'browse') return;
    const fingerprint = (entries) =>
      JSON.stringify(entries.map((entry) => [entry.path, entry.size, entry.modified]));
    if (fingerprint(reply.entries) === fingerprint(state.entries)) return;
    state.listing = reply;
    state.entries = reply.entries;
    renderEntries();
    renderStatus();
  }

  function onEntryClick(event) {
    const card = event.target.closest('.entry');
    if (!card || card.classList.contains('skeleton')) return;
    if (suppressClick) {
      suppressClick = false;
      return;
    }
    if (event.target.closest('.entry-check')) return;
    const path = card.dataset.path;
    const list = items();
    const index = list.findIndex((entry) => entry.path === path);
    if (event.ctrlKey || event.metaKey || event.shiftKey || st().selection.size) {
      if (event.shiftKey && lastIndex >= 0 && index >= 0) {
        const [from, to] = lastIndex < index ? [lastIndex, index] : [index, lastIndex];
        list.slice(from, to + 1).forEach((entry) => st().selection.add(entry.path));
      } else {
        SN.state.toggleSelect(path);
      }
      lastIndex = index;
      renderEntries();
      renderSelection();
      return;
    }
    openByPath(path);
  }

  function onEntryChange(event) {
    const checkbox = event.target;
    if (!checkbox.matches || !checkbox.matches('.entry-check input')) return;
    const card = checkbox.closest('.entry');
    if (!card) return;
    SN.state.toggleSelect(card.dataset.path);
    card.classList.toggle('selected', checkbox.checked);
    renderSelection();
  }

  function onEntryContext(event) {
    const card = event.target.closest('.entry');
    if (!card) return;
    event.preventDefault();
    const list = items();
    const entry = list.find((item) => item.path === card.dataset.path);
    if (!entry) return;
    if (!st().selection.has(entry.path)) {
      st().selection.clear();
      st().selection.add(entry.path);
      renderEntries();
      renderSelection();
    }
    entryMenu(entry, event.clientX, event.clientY);
  }

  function entryMenu(entry, x, y) {
    const isDir = entry.kind === 'dir';
    SN.contextMenu(x, y, [
      { label: SN.t('action.open'), icon: isDir ? 'folder' : 'eye', action: () => open(entry) },
      {
        label: isDir ? 'ZIP' : SN.t('action.download'),
        icon: 'download',
        action: () => download([entry.path]),
      },
      isDir
        ? {
            label: SN.t('action.tar'),
            icon: 'archive',
            action: () => { location.href = SN.api.tarUrl(rootId(), entry.path); },
          }
        : null,
      isDir && window.showDirectoryPicker
        ? {
            label: SN.t('action.folderDownload'),
            icon: 'folder',
            action: () => downloadFolder(entry),
          }
        : null,
      { label: SN.t('action.copy'), icon: 'link', action: () => copyLink(entry) },
      !isDir
        ? {
            label: SN.t('action.shareLink'),
            icon: 'external',
            action: () => createShareLink(entry),
          }
        : null,
      {
        label: SN.state.isFavorite(rootId(), entry.path)
          ? SN.t('action.unpin')
          : SN.t('action.pin'),
        icon: SN.state.isFavorite(rootId(), entry.path) ? 'close' : 'plus',
        action: () => {
          const pinned = SN.state.toggleFavorite({
            rootId: rootId(),
            path: entry.path,
            name: entry.name,
            kind: entry.kind,
          });
          renderRoots();
          SN.toast(SN.t(pinned ? 'pin.added' : 'pin.removed'));
        },
      },
      {
        label: SN.t('action.move'),
        icon: 'folderPlus',
        action: () =>
          promptMove(
            st().selection.has(entry.path)
              ? Array.from(st().selection)
              : [entry.path]
          ),
      },
      {
        label: SN.t('action.copyTo'),
        icon: 'file',
        action: () =>
          promptCopy(
            st().selection.has(entry.path)
              ? Array.from(st().selection)
              : [entry.path]
          ),
      },
      { separator: true },
      { label: SN.t('action.rename'), icon: 'pencil', action: () => renamePath(entry.path) },
      {
        label: SN.t('action.delete'),
        icon: 'trash',
        danger: true,
        action: () => deletePaths([entry.path]),
      },
      { separator: true },
      { label: SN.t('viewer.info'), icon: 'info', action: () => showInfo(entry) },
    ]);
  }

  function openByPath(path) {
    const entry = items().find((item) => item.path === path)
      || st().entries.find((item) => item.path === path);
    if (entry) open(entry);
  }

  function open(entry) {
    if (entry.kind === 'dir') {
      SN.state.navigate(st().rootId, entry.path);
      return;
    }
    const list = items().filter((item) => item.kind === 'file');
    SN.viewer.open(entry, list);
  }

  function parentOf(path) {
    const index = (path || '').lastIndexOf('/');
    return index < 0 ? '' : path.slice(0, index);
  }

  function download(paths) {
    if (!paths.length) return;
    if (paths.length === 1) {
      const entry = st().entries.find((item) => item.path === paths[0]);
      if (entry && entry.kind === 'dir') {
        location.href = SN.api.zipUrl(rootId(), paths[0]);
        return;
      }
      const anchor = document.createElement('a');
      anchor.href = SN.api.rawUrl(rootId(), paths[0], true);
      anchor.download = (paths[0].split('/').pop() || 'file');
      anchor.click();
      return;
    }
    location.href = SN.api.zipSelectionUrl(rootId(), paths);
  }

  async function copyLink(entry) {
    const url = location.origin + SN.api.rawUrl(rootId(), entry.path, false);
    if (await SN.copy(url)) SN.toast(SN.t('copied'));
  }

  /// Temporary public link for one file, with an expiry in minutes.
  async function createShareLink(entry) {
    const minutes = await SN.dialog({
      title: SN.t('action.shareLink'),
      text: SN.t('link.minutes'),
      input: true,
      value: '60',
    });
    if (minutes === false) return;
    try {
      const reply = await SN.api.createLink(rootId(), entry.path, Number(minutes) || 0);
      if (await SN.copy(reply.url)) SN.toast(SN.t('link.copied'));
      SN.dialog({
        title: SN.t('action.shareLink'),
        text: reply.url,
        image: '/api/qr?data=' + encodeURIComponent(reply.url),
        okText: SN.t('action.ok'),
      });
    } catch (error) {
      SN.toast(error.message, 'error');
    }
  }

  async function renamePath(path) {
    const entry = st().entries.find((item) => item.path === path) || { path, name: path.split('/').pop() };
    const name = await SN.dialog({
      title: SN.t('action.rename'),
      input: true,
      value: entry.name,
      okText: SN.t('action.save'),
    });
    if (!name || name === entry.name) return;
    const parent = parentOf(path);
    try {
      await SN.api.rename(rootId(), path, parent ? parent + '/' + name : name, false);
      SN.state.clearSelection();
      reload();
    } catch (error) {
      SN.toast(error.message, 'error');
    }
  }

  async function deletePaths(paths) {
    if (!paths.length) return;
    const ok = await SN.dialog({
      title: SN.t('action.delete'),
      text: paths.length > 1 ? SN.t('confirm.delete') : SN.t('confirm.deleteOne'),
      okText: SN.t('action.delete'),
      danger: true,
    });
    if (!ok) return;
    try {
      const reply = await SN.api.remove(rootId(), paths);
      if (reply.errors && reply.errors.length) SN.toast(reply.errors[0].error, 'error');
      SN.state.clearSelection();
      reload();
    } catch (error) {
      SN.toast(error.message, 'error');
    }
  }

  /// Audit trail as a CSV file (Excel-friendly with the BOM).
  function downloadAudit(entries) {
    const rows = [
      ['time', 'peer', 'action', 'path', 'bytes', 'ok'],
      ...entries.map((item) => [item.at, item.peer, item.action, item.path, item.bytes, item.ok]),
    ];
    const csv = rows
      .map((row) => row.map((cell) => '"' + String(cell).replaceAll('"', '""') + '"').join(','))
      .join('\r\n');
    const blob = new Blob(['\ufeff' + csv], { type: 'text/csv;charset=utf-8' });
    const anchor = document.createElement('a');
    anchor.href = URL.createObjectURL(blob);
    anchor.download = 'shadow-share-audit.csv';
    anchor.click();
    URL.revokeObjectURL(anchor.href);
  }

  function showInfo(entry) {
    const lines = [
      entry.name,
      SN.t('info.path') + ': ' + (entry.path || '/'),
      entry.kind === 'dir' ? '' : SN.t('info.size') + ': ' + SN.bytes(entry.size),
      entry.mime ? SN.t('info.type') + ': ' + entry.mime : '',
      entry.modified ? SN.t('info.modified') + ': ' + SN.date(entry.modified) : '',
    ].filter(Boolean);
    SN.dialog({ title: SN.t('viewer.info'), text: lines.join('\n') });
  }

  async function search(query) {
    const text = query.trim();
    if (st().mode === 'home') {
      if (text) globalSearch(text);
      else {
        searchToken += 1;
        homeResults = null;
        renderHome();
      }
      return;
    }
    if (!text) {
      st().mode = 'browse';
      st().query = '';
      st().searchHits = null;
      document.getElementById('search-clear').hidden = true;
      reload();
      return;
    }
    st().mode = 'search';
    st().query = text;
    document.getElementById('search-clear').hidden = false;
    try {
      const reply = await SN.api.search(rootId(), text);
      if (st().query !== text) return;
      st().searchHits = reply;
      renderEntries();
      renderStatus();
      if (reply.indexing) {
        setTimeout(() => {
          if (st().query === text && st().mode === 'search') search(text);
        }, 1600);
      }
    } catch (error) {
      banner(error.message, 'error');
    }
  }

  function showRecent() {
    st().mode = 'recent';
    const host = document.getElementById('listing');
    const items = st().recent;
    document.getElementById('empty').hidden = items.length > 0;
    if (!items.length) {
      document.getElementById('empty').querySelector('p').textContent = SN.t('empty.recent');
      host.innerHTML = '';
      return;
    }
    host.innerHTML =
      '<div class="results-head"><span>' + SN.t('nav.recent') + '</span>' +
      '<button class="chip-btn" id="recent-clear">' + SN.t('action.clear') + '</button></div>' +
      items.map((item) =>
        '<div class="entry recent" data-root="' + SN.escape(item.rootId) + '" data-path="' +
        SN.escape(item.path) + '" tabindex="0">' +
        '<div class="entry-thumb ' + SN.fileVisual(item).tone + '"><span class="file-ico">' +
        SN.icon(SN.fileVisual(item).icon) + '</span></div>' +
        '<div class="entry-body"><div class="entry-name">' + SN.escape(item.name) + '</div>' +
        '<div class="entry-meta">' + (item.size ? SN.bytes(item.size) + ' · ' : '') + SN.date(item.at) + '</div></div>' +
        '</div>'
      ).join('');
    host.querySelectorAll('.entry.recent').forEach((card) => {
      card.addEventListener('click', () => {
        const item = items.find((old) => old.path === card.dataset.path && old.rootId === card.dataset.root);
        if (!item) return;
        st().pendingOpen = item.path;
        SN.state.navigate(item.rootId, parentOf(item.path));
      });
    });
    document.getElementById('recent-clear').addEventListener('click', () => {
      SN.state.clearRecent();
      showRecent();
    });
  }

  async function showSessions() {
    st().mode = 'sessions';
    const host = document.getElementById('listing');
    document.getElementById('empty').hidden = true;
    host.innerHTML = '<div class="results-head"><span>' + SN.t('sessions.title') + '</span></div>';
    try {
      const reply = await SN.api.sessions();
      const sessions = reply.sessions || [];
      host.innerHTML +=
        '<div class="dav-card"><div><strong>' + SN.t('sessions.dav') + '</strong><div class="muted small">' +
        SN.escape(SN.api.davUrl()) + '</div></div><button class="chip-btn" id="dav-copy">' +
        SN.icon('link') + ' ' + SN.t('action.copy') + '</button></div>' +
        (st().session && st().session.open
          ? '<p class="muted pad">' + SN.t('sessions.open') + '</p>'
          : sessions.length
            ? sessions.map((session) =>
                '<div class="session-row"><span class="file-ico tone-folder">' + SN.icon('devices') + '</span>' +
                '<div class="session-body"><strong>' + SN.escape(session.agent || 'Browser') + '</strong>' +
                '<div class="muted small">' + SN.escape(session.peer || '') + ' · ' + SN.date(new Date(session.last_seen).getTime()) + '</div></div>' +
                '<button class="icon-btn danger session-revoke" data-id="' + SN.escape(session.id) + '" title="' + SN.t('nav.logout') + '">' + SN.icon('close') + '</button></div>'
              ).join('')
            : '<p class="muted pad">' + SN.t('sessions.empty') + '</p>');
      if (!(st().session && st().session.open)) {
        host.innerHTML +=
          '<button class="ghost-btn danger sessions-clear" id="sessions-clear">' +
          SN.icon('logout') + ' ' + SN.t('sessions.clear') + '</button>';
      }
      const linksReply = await SN.api.links().catch(() => ({ links: [] }));
      const links = linksReply.links || [];
      host.innerHTML +=
        '<div class="results-head"><span>' + SN.t('links.title') + '</span></div>' +
        (links.length
          ? links.map((link) =>
              '<div class="session-row link-row"><span class="file-ico tone-archive">' + SN.icon('link') + '</span>' +
              '<div class="session-body"><strong>' + SN.escape(link.name) + '</strong>' +
              '<div class="muted small">' + SN.escape(link.path) + ' · ' +
              (link.expires
                ? SN.t('links.until') + ' ' + SN.date(new Date(link.expires).getTime())
                : SN.t('links.forever')) +
              '</div></div><button class="icon-btn danger link-revoke" data-token="' + SN.escape(link.token) + '">' + SN.icon('close') + '</button></div>'
            ).join('')
          : '<p class="muted pad">' + SN.t('links.empty') + '</p>');
      const clear = document.getElementById('sessions-clear');
      if (clear) clear.addEventListener('click', async () => {
        const ok = await SN.dialog({ title: SN.t('sessions.clear'), text: SN.t('sessions.clearAsk'), danger: true, okText: SN.t('action.ok') });
        if (!ok) return;
        try { await SN.api.clearSessions(); showSessions(); } catch (error) { SN.toast(error.message, 'error'); }
      });
      host.querySelectorAll('.session-revoke').forEach((button) =>
        button.addEventListener('click', async () => {
          try { await SN.api.revokeSession(button.dataset.id); showSessions(); }
          catch (error) { SN.toast(error.message, 'error'); }
        })
      );
      host.querySelectorAll('.link-revoke').forEach((button) =>
        button.addEventListener('click', async () => {
          try { await SN.api.revokeLink(button.dataset.token); showSessions(); }
          catch (error) { SN.toast(error.message, 'error'); }
        })
      );
      const copy = document.getElementById('dav-copy');
      if (copy) copy.addEventListener('click', async () => {
        if (await SN.copy(SN.api.davUrl())) SN.toast(SN.t('copied'));
      });

      const trail = await SN.api.audit().catch(() => ({ entries: [] }));
      const entries = trail.entries || [];
      host.innerHTML +=
        '<div class="results-head"><span>' + SN.t('audit.title') + '</span>' +
        (entries.length
          ? '<button class="chip-btn" id="audit-export">' + SN.t('action.download') + '</button>' +
            '<button class="chip-btn" id="audit-clear">' + SN.t('action.clear') + '</button>'
          : '') +
        '</div>' +
        (entries.length
          ? entries
              .slice(0, 60)
              .map(
                (item) =>
                  '<div class="audit-row' + (item.ok ? '' : ' failed') + '">' +
                  '<span class="audit-action">' + SN.escape(item.action) + '</span>' +
                  '<span class="audit-path">' + SN.escape(item.path || '—') + '</span>' +
                  '<span class="muted small">' + SN.escape(item.peer) + ' · ' +
                  SN.date(new Date(item.at).getTime()) + '</span></div>'
              )
              .join('')
          : '<p class="muted pad">' + SN.t('audit.empty') + '</p>');
      const clearAudit = document.getElementById('audit-clear');
      if (clearAudit) clearAudit.addEventListener('click', async () => {
        await SN.api.clearAudit().catch(() => {});
        showSessions();
      });
      const exportAudit = document.getElementById('audit-export');
      if (exportAudit) exportAudit.addEventListener('click', () => downloadAudit(entries));
    } catch (error) {
      banner(error.message, 'error');
    }
  }

  function banner(message, kind) {
    const host = document.getElementById('banner');
    host.hidden = false;
    host.className = 'banner ' + (kind || '');
    host.textContent = message;
    if (kind !== 'error') {
      setTimeout(() => { host.hidden = true; }, 3000);
    }
  }

  function selectAll() {
    const paths = items().map((entry) => entry.path);
    if (st().selection.size === paths.length) SN.state.clearSelection();
    else SN.state.selectAll(paths);
    renderEntries();
    renderSelection();
  }

  return {
    init, load, reload, render, search, showRecent, showSessions, showHome,
    open, download, deletePaths, renamePath, selectAll, banner,
    parentOf, refreshIfChanged, folderPicker,
  };
})();
