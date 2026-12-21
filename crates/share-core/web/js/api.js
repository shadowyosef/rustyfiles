// api.js - every HTTP call and URL the page needs.
window.SN = window.SN || {};

SN.hooks = SN.hooks || {};

SN.api = (function () {
  class ApiError extends Error {
    constructor(message, status, data) {
      super(message);
      this.status = status;
      this.pending = !!(data && data.pending);
    }
  }

  async function check(response) {
    if (response.ok) {
      const type = response.headers.get('Content-Type') || '';
      return type.includes('json') ? response.json() : response;
    }
    let message = response.statusText || ('HTTP ' + response.status);
    let data = null;
    try {
      data = await response.json();
      if (data && data.error) message = data.error;
    } catch (_) { /* not json */ }
    if (response.status === 401 && SN.hooks.onUnauthorized) SN.hooks.onUnauthorized(data);
    throw new ApiError(message, response.status, data);
  }

  function qs(params) {
    if (!params) return '';
    const parts = [];
    for (const [key, value] of Object.entries(params)) {
      if (value == null) continue;
      const values = Array.isArray(value) ? value : [value];
      for (const item of values) {
        // encodeURIComponent keeps spaces as %20 and '+' as %2B.
        parts.push(encodeURIComponent(key) + '=' + encodeURIComponent(String(item)));
      }
    }
    return parts.length ? '?' + parts.join('&') : '';
  }

  function get(path, params) {
    return fetch(path + qs(params), { credentials: 'same-origin' }).then(check);
  }

  function send(method, path, body, params) {
    return fetch(path + qs(params), {
      method,
      credentials: 'same-origin',
      headers: body === undefined ? {} : { 'Content-Type': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body),
    }).then(check);
  }

  function put(path, params, blob, signal) {
    return fetch(path + qs(params), {
      method: 'PUT',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/octet-stream' },
      body: blob,
      signal,
    }).then(check);
  }

  return {
    ApiError,

    info: () => get('/api/info'),
    login: (password) => send('POST', '/api/login', { password }),
    logout: () => send('POST', '/api/logout'),
    session: () => get('/api/session'),
    sessions: () => get('/api/sessions'),
    clearSessions: () => send('POST', '/api/sessions/clear'),
    roots: () => get('/api/roots'),
    list: (root, path, offset, limit) =>
      get('/api/list', { root, path: path || '', offset: offset || 0, limit: limit || 1000 }),
    stat: (root, path) => get('/api/stat', { root, path }),
    search: (root, query) => get('/api/search', { root, q: query }),
    archive: (root, path, password) => get('/api/archive', { root, path, password }),
    extractArchive: (root, path, dest) =>
      send('POST', '/api/archive/extract', { path, dest }, { root }),
    doc: (root, path) => get('/api/doc', { root, path }),

    mkdir: (root, path) => send('POST', '/api/mkdir', { path }, { root }),
    rename: (root, from, to, overwrite) =>
      send('POST', '/api/rename', { from, to, overwrite: !!overwrite }, { root }),
    remove: (root, paths) => send('POST', '/api/delete', { paths }, { root }),
    copy: (root, from, to, overwrite) =>
      send('POST', '/api/copy', { from, to, overwrite: !!overwrite }, { root }),
    createLink: (root, path, minutes) =>
      send('POST', '/api/links', { path, minutes }, { root }),
    links: () => get('/api/links'),
    revokeLink: (token) => send('POST', '/api/links/revoke', { token }),
    revokeSession: (id) => send('POST', '/api/sessions/revoke', { id }),
    audit: () => get('/api/audit'),
    clearAudit: () => send('POST', '/api/audit/clear'),

    uploadInit: (root, path, name, size, conflict) =>
      send('POST', '/api/upload/init', { path, name, size, conflict }, { root }),
    uploadChunk: (id, offset, blob, signal) =>
      put('/api/upload/chunk', { id, offset }, blob, signal),
    uploadComplete: (id) => send('POST', '/api/upload/complete', { id }),
    uploadAbort: (id) => send('POST', '/api/upload/abort', { id }),
    uploadRaw: (root, path, name, file, conflict, signal) =>
      fetch('/api/upload/raw' + qs({ root, path, name, conflict }), {
        method: 'PUT',
        credentials: 'same-origin',
        headers: { 'Content-Type': 'application/octet-stream' },
        body: file,
        signal,
      }).then(check),

    // --- URLs for elements that load media by themselves ---------------
    rawUrl: (root, path, download) =>
      '/raw' + qs({ root, path, dl: download ? 1 : null }),
    thumbUrl: (root, path, width) =>
      '/api/thumb' + qs({ root, path, w: width || 256 }),
    zipUrl: (root, path) => '/api/zip' + qs({ root, path }),
    tarUrl: (root, path) => '/api/tar' + qs({ root, path }),
    zipSelectionUrl: (root, paths) => '/api/zip' + qs({ root, sel: paths }),
    archiveRawUrl: (root, path, entry, password) =>
      '/archive/raw' + qs({ root, path, entry, password }),
    davUrl: () => location.origin + '/dav/',
  };
})();
