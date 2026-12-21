// state.js - shared state, hash routing, selection and sorting.
window.SN = window.SN || {};

SN.state = (function () {
  const state = {
    session: null,
    roots: [],
    rootId: null,
    path: '',
    listing: null,
    entries: [],
    view: SN.store.get('view', 'grid'),
    sort: SN.store.get('sort', 'name'),
    dir: SN.store.get('dir', 'asc'),
    query: '',
    searchHits: null,
    selection: new Set(),
    archive: null,
    viewing: null,
    recent: SN.store.get('recent', []),
    favorites: SN.store.get('favorites', []),
    mode: 'browse',
  };

  function root() {
    return state.roots.find((item) => item.id === state.rootId) || state.roots[0] || null;
  }

  function encodePath(path) {
    return (path || '')
      .split('/')
      .filter(Boolean)
      .map(encodeURIComponent)
      .join('/');
  }

  function routeFor(rootId, path) {
    return '#/r/' + encodeURIComponent(rootId || '') + '/' + encodePath(path);
  }

  function parseRoute() {
    const match = location.hash.match(/^#\/r\/([^/]+)(?:\/(.*))?$/);
    if (!match) return null;
    const path = (match[2] || '')
      .split('/')
      .filter(Boolean)
      .map((part) => {
        try { return decodeURIComponent(part); } catch (_) { return part; }
      })
      .join('/');
    return { rootId: decodeURIComponent(match[1]), path };
  }

  function navigate(rootId, path, replace) {
    const hash = routeFor(rootId, path);
    if (location.hash === hash) {
      window.dispatchEvent(new HashChangeEvent('hashchange'));
      return;
    }
    if (replace) history.replaceState(null, '', hash);
    else location.hash = hash;
  }

  function pushRecent(entry) {
    if (!entry || entry.kind === 'dir') return;
    const item = {
      rootId: state.rootId,
      path: entry.path,
      name: entry.name,
      preview: entry.preview,
      mime: entry.mime,
      size: entry.size,
      at: Date.now(),
    };
    state.recent = [
      item,
      ...state.recent.filter((old) => !(old.path === item.path && old.rootId === item.rootId)),
    ].slice(0, 100);
    SN.store.set('recent', state.recent);
  }

  function clearRecent() {
    state.recent = [];
    SN.store.set('recent', []);
  }

  function isFavorite(rootId, path) {
    return state.favorites.some((item) => item.rootId === rootId && item.path === path);
  }

  /// Adds or removes a pinned folder/file; returns true when it was pinned.
  function toggleFavorite(item) {
    const exists = isFavorite(item.rootId, item.path);
    if (exists) {
      state.favorites = state.favorites.filter(
        (old) => !(old.rootId === item.rootId && old.path === item.path)
      );
    } else {
      state.favorites = [{ ...item, at: Date.now() }, ...state.favorites].slice(0, 50);
    }
    SN.store.set('favorites', state.favorites);
    return !exists;
  }

  function toggleSelect(path) {
    if (state.selection.has(path)) state.selection.delete(path);
    else state.selection.add(path);
  }

  function selectAll(paths) {
    paths.forEach((path) => state.selection.add(path));
  }

  function clearSelection() {
    state.selection.clear();
  }

  function sorted(entries) {
    const factor = state.dir === 'asc' ? 1 : -1;
    return [...entries].sort((a, b) => {
      if (a.kind !== b.kind) return a.kind === 'dir' ? -1 : 1;
      switch (state.sort) {
        case 'size': return (a.size - b.size) * factor;
        case 'date': return (a.modified - b.modified) * factor;
        case 'type': return (a.ext || '').localeCompare(b.ext || '') * factor;
        default:
          return a.name.localeCompare(b.name, undefined, {
            numeric: true,
            sensitivity: 'base',
          }) * factor;
      }
    });
  }

  function setView(view) {
    state.view = view;
    SN.store.set('view', view);
  }

  function setSort(sort) {
    if (state.sort === sort) state.dir = state.dir === 'asc' ? 'desc' : 'asc';
    else {
      state.sort = sort;
      state.dir = 'asc';
    }
    SN.store.set('sort', state.sort);
    SN.store.set('dir', state.dir);
  }

  return {
    data: state,
    root,
    navigate,
    parseRoute,
    routeFor,
    pushRecent,
    clearRecent,
    isFavorite,
    toggleFavorite,
    toggleSelect,
    selectAll,
    clearSelection,
    sorted,
    setView,
    setSort,
  };
})();
