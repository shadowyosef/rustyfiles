// utils.js - DOM helpers, icons, formatting, dialogs and toasts.
window.SN = window.SN || {};

SN.$ = (selector, root) => (root || document).querySelector(selector);
SN.$$ = (selector, root) => Array.from((root || document).querySelectorAll(selector));

SN.escape = function (text) {
  return String(text == null ? '' : text)
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&#39;');
};

SN.bytes = function (value) {
  const number = Number(value) || 0;
  if (number < 1024) return number + ' B';
  const units = ['KB', 'MB', 'GB', 'TB', 'PB'];
  let size = number / 1024;
  let unit = 0;
  while (size >= 1024 && unit < units.length - 1) {
    size /= 1024;
    unit += 1;
  }
  return size.toFixed(size >= 100 ? 0 : size >= 10 ? 1 : 2) + ' ' + units[unit];
};

SN.date = function (ms) {
  if (!ms) return '';
  const date = new Date(ms);
  const lang = SN.i18n ? SN.i18n.lang : 'en';
  try {
    return new Intl.DateTimeFormat(lang === 'ar' ? 'ar' : 'en', {
      year: 'numeric', month: 'short', day: 'numeric',
      hour: '2-digit', minute: '2-digit',
    }).format(date);
  } catch (_) {
    return date.toISOString().slice(0, 16).replace('T', ' ');
  }
};

SN.duration = function (seconds) {
  if (!isFinite(seconds) || seconds < 0) return '0:00';
  const total = Math.round(seconds);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const pad = (n) => String(n).padStart(2, '0');
  return h > 0 ? h + ':' + pad(m) + ':' + pad(s) : m + ':' + pad(s);
};

SN.debounce = function (fn, wait) {
  let timer = null;
  return function (...args) {
    clearTimeout(timer);
    timer = setTimeout(() => fn.apply(this, args), wait);
  };
};

SN.throttle = function (fn, wait) {
  let last = 0;
  let timer = null;
  return function (...args) {
    const now = Date.now();
    const remaining = wait - (now - last);
    if (remaining <= 0) {
      last = now;
      fn.apply(this, args);
    } else if (!timer) {
      timer = setTimeout(() => {
        timer = null;
        last = Date.now();
        fn.apply(this, args);
      }, remaining);
    }
  };
};

SN.copy = async function (text) {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch (_) {
    const area = document.createElement('textarea');
    area.value = text;
    area.style.position = 'fixed';
    area.style.opacity = '0';
    document.body.appendChild(area);
    area.select();
    let ok = false;
    try { ok = document.execCommand('copy'); } catch (_) { ok = false; }
    area.remove();
    return ok;
  }
};

SN.store = {
  key(name) { return 'sn.share.' + name; },
  get(name, fallback) {
    try {
      const raw = localStorage.getItem(this.key(name));
      return raw == null ? fallback : JSON.parse(raw);
    } catch (_) { return fallback; }
  },
  set(name, value) {
    try { localStorage.setItem(this.key(name), JSON.stringify(value)); } catch (_) {}
  },
  remove(name) {
    try { localStorage.removeItem(this.key(name)); } catch (_) {}
  },
};

SN.toast = function (message, kind) {
  const host = document.getElementById('toasts');
  if (!host) return;
  const element = document.createElement('div');
  element.className = 'toast ' + (kind || 'info');
  element.textContent = message;
  host.appendChild(element);
  setTimeout(() => element.classList.add('leaving'), 2800);
  setTimeout(() => element.remove(), 3300);
};

// Opens the shared dialog. Resolves to false on cancel, a string when an
// input is requested, or true for a plain confirmation.
SN.dialog = function ({ title, text, input, value, okText, danger, image }) {
  return new Promise((resolve) => {
    const box = document.getElementById('dialog');
    const titleEl = document.getElementById('dialog-title');
    const textEl = document.getElementById('dialog-text');
    const inputEl = document.getElementById('dialog-input');
    const imageEl = document.getElementById('dialog-image');
    const ok = document.getElementById('dialog-ok');
    const cancel = document.getElementById('dialog-cancel');
    titleEl.textContent = title || '';
    textEl.textContent = text || '';
    textEl.hidden = !text;
    inputEl.hidden = !input;
    inputEl.value = value || '';
    if (image) {
      imageEl.src = image;
      imageEl.hidden = false;
    } else {
      imageEl.hidden = true;
      imageEl.removeAttribute('src');
    }
    ok.textContent = okText || SN.t('action.ok');
    ok.classList.toggle('danger', !!danger);
    cancel.textContent = SN.t('action.cancel');
    box.classList.remove('hidden');

    const cleanup = () => {
      box.classList.add('hidden');
      ok.removeEventListener('click', onOk);
      cancel.removeEventListener('click', onCancel);
      inputEl.removeEventListener('keydown', onKey);
      box.removeEventListener('click', onBackdrop);
      document.removeEventListener('keydown', onKey);
    };
    const finish = (result) => { cleanup(); resolve(result); };
    const onOk = () => finish(input ? inputEl.value.trim() : true);
    const onCancel = () => finish(false);
    const onKey = (event) => {
      if (event.key === 'Enter') { event.preventDefault(); onOk(); }
      else if (event.key === 'Escape') { event.preventDefault(); onCancel(); }
    };
    const onBackdrop = (event) => { if (event.target === box) onCancel(); };
    ok.addEventListener('click', onOk);
    cancel.addEventListener('click', onCancel);
    inputEl.addEventListener('keydown', onKey);
    box.addEventListener('click', onBackdrop);
    document.addEventListener('keydown', onKey);
    if (input) { inputEl.focus(); inputEl.select(); } else { ok.focus(); }
  });
};

// --- icons -------------------------------------------------------------
const ICON_PATHS = {
  folder: '<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>',
  file: '<path d="M7 3h7l5 5v13H7z"/><path d="M14 3v5h5"/>',
  image: '<rect x="3" y="5" width="18" height="14" rx="2"/><circle cx="8.5" cy="10" r="1.5"/><path d="M21 15l-5-5L5 21"/>',
  video: '<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M10 9l6 3-6 3z"/>',
  audio: '<path d="M9 18V6l10-2v12"/><circle cx="6" cy="18" r="3"/><circle cx="16" cy="16" r="3"/>',
  pdf: '<path d="M7 3h7l5 5v13H7z"/><path d="M14 3v5h5"/><path d="M9.5 17v-4h1.2a1.3 1.3 0 0 1 0 2.6H9.5M13 17v-4h1.4a2 2 0 0 1 0 4z"/>',
  text: '<path d="M7 3h7l5 5v13H7z"/><path d="M14 3v5h5"/><path d="M9.5 13h5M9.5 16h5M9.5 10h2"/>',
  code: '<path d="M8 8l-4 4 4 4M16 8l4 4-4 4M13 6l-2 12"/>',
  archive: '<path d="M4 7h16v13H4z"/><path d="M4 7l2-3h12l2 3"/><path d="M10 11h4"/>',
  doc: '<path d="M7 3h7l5 5v13H7z"/><path d="M14 3v5h5"/><path d="M9.5 12h5M9.5 15h5M9.5 18h3"/>',
  upload: '<path d="M12 16V4M7 9l5-5 5 5"/><path d="M5 16v4h14v-4"/>',
  download: '<path d="M12 4v12M7 11l5 5 5-5"/><path d="M5 16v4h14v-4"/>',
  trash: '<path d="M4 7h16M9 7V5h6v2M6 7l1 13h10l1-13"/><path d="M10 11v6M14 11v6"/>',
  pencil: '<path d="M4 20l4-1 11-11-3-3L5 16z"/><path d="M14 5l3 3"/>',
  close: '<path d="M6 6l12 12M18 6L6 18"/>',
  search: '<circle cx="11" cy="11" r="7"/><path d="M20 20l-4-4"/>',
  grid: '<rect x="4" y="4" width="7" height="7" rx="1"/><rect x="13" y="4" width="7" height="7" rx="1"/><rect x="4" y="13" width="7" height="7" rx="1"/><rect x="13" y="13" width="7" height="7" rx="1"/>',
  list: '<path d="M8 6h12M8 12h12M8 18h12"/><circle cx="4.5" cy="6" r="1"/><circle cx="4.5" cy="12" r="1"/><circle cx="4.5" cy="18" r="1"/>',
  sort: '<path d="M7 4v16M3 8l4-4 4 4"/><path d="M17 20V4M13 16l4 4 4-4"/>',
  more: '<circle cx="5" cy="12" r="1.5"/><circle cx="12" cy="12" r="1.5"/><circle cx="19" cy="12" r="1.5"/>',
  back: '<path d="M9 6l-6 6 6 6"/><path d="M3 12h18"/>',
  forward: '<path d="M15 6l6 6-6 6"/><path d="M21 12H3"/>',
  up: '<path d="M12 20V5M5 12l7-7 7 7"/>',
  refresh: '<path d="M20 11a8 8 0 1 0-2.3 6.3"/><path d="M20 4v7h-7"/>',
  menu: '<path d="M4 7h16M4 12h16M4 17h16"/>',
  clock: '<circle cx="12" cy="12" r="8"/><path d="M12 8v5l3 2"/>',
  devices: '<rect x="3" y="5" width="13" height="10" rx="2"/><path d="M8 19h6"/><rect x="17" y="9" width="4" height="9" rx="1"/>',
  globe: '<circle cx="12" cy="12" r="8"/><path d="M4 12h16M12 4c2.5 2.2 2.5 13.8 0 16M12 4c-2.5 2.2-2.5 13.8 0 16"/>',
  moon: '<path d="M20 14A8 8 0 0 1 10 4a8 8 0 1 0 10 10z"/>',
  sun: '<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M2 12h2M20 12h2M5 5l1.5 1.5M17.5 17.5L19 19M19 5l-1.5 1.5M6.5 17.5L5 19"/>',
  logout: '<path d="M15 4h4v16h-4"/><path d="M10 12H3M7 8l-4 4 4 4"/>',
  lock: '<rect x="5" y="10" width="14" height="10" rx="2"/><path d="M8 10V7a4 4 0 0 1 8 0v3"/>',
  chevronLeft: '<path d="M14 6l-6 6 6 6"/>',
  chevronRight: '<path d="M10 6l6 6-6 6"/>',
  chevronDown: '<path d="M6 10l6 6 6-6"/>',
  play: '<path d="M8 5l11 7-11 7z"/>',
  pause: '<path d="M8 5v14M16 5v14"/>',
  external: '<path d="M14 4h6v6"/><path d="M20 4l-9 9"/><path d="M18 14v5H5V6h5"/>',
  inbox: '<path d="M4 5h16v14H4z"/><path d="M4 13h5l1 3h4l1-3h5"/>',
  check: '<path d="M4 12l5 5L20 6"/>',
  plus: '<path d="M12 5v14M5 12h14"/>',
  camera: '<path d="M4 8h3l2-3h6l2 3h3v11H4z"/><circle cx="12" cy="13" r="3.5"/>',
  folderPlus: '<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/><path d="M12 11v6M9 14h6"/>',
  link: '<path d="M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1.5 1.5"/><path d="M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1.5-1.5"/>',
  info: '<circle cx="12" cy="12" r="8"/><path d="M12 11v5M12 8h.01"/>',
  fullscreen: '<path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/>',
  pip: '<rect x="3" y="5" width="18" height="14" rx="2"/><rect x="12" y="11" width="7" height="6" rx="1"/>',
  loop: '<path d="M17 3l4 4-4 4"/><path d="M3 11V9a2 2 0 0 1 2-2h16"/><path d="M7 21l-4-4 4-4"/><path d="M21 13v2a2 2 0 0 1-2 2H3"/>',
  speed: '<path d="M12 20a8 8 0 1 1 8-8"/><path d="M12 12l4-4"/><path d="M20 12h2M2 12h2"/>',
  volume: '<path d="M4 9v6h4l5 4V5L8 9z"/><path d="M16 9a4 4 0 0 1 0 6M18.5 6.5a8 8 0 0 1 0 11"/>',
  mute: '<path d="M4 9v6h4l5 4V5L8 9z"/><path d="M17 9l4 6M21 9l-4 6"/>',
  select: '<path d="M4 4h6M4 4v6M20 4h-6M20 4v6M4 20h6M4 20v-6M20 20h-6M20 20v-6"/>',
  home: '<path d="M4 11l8-7 8 7"/><path d="M6 10v9h12v-9"/>',
  eye: '<path d="M2 12s4-7 10-7 10 7 10 7-4 7-10 7-10-7-10-7z"/><circle cx="12" cy="12" r="3"/>',
  drive: '<rect x="3" y="4" width="18" height="7" rx="2"/><rect x="3" y="13" width="18" height="7" rx="2"/><path d="M7 7.5h.01M7 16.5h.01"/>',
};

SN.icon = function (name, className) {
  const inner = ICON_PATHS[name] || ICON_PATHS.file;
  return (
    '<svg class="svg-icon ' + (className || '') + '" viewBox="0 0 24 24" fill="none" ' +
    'stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" ' +
    'aria-hidden="true">' + inner + '</svg>'
  );
};

// Client-side mirror of the server's preview classification, used for
// search results that only carry a name.
SN.previewOf = function (name) {
  const ext = ((name || '').split('.').pop() || '').toLowerCase();
  const groups = {
    image: ['png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp', 'ico', 'tif', 'tiff', 'avif', 'heic', 'heif', 'svg'],
    video: ['mp4', 'm4v', 'webm', 'ogv', 'mkv', 'avi', 'mov', 'wmv', 'flv'],
    audio: ['mp3', 'm4a', 'aac', 'wav', 'flac', 'ogg', 'oga', 'opus', 'wma'],
    pdf: ['pdf'],
    markdown: ['md', 'markdown'],
    json: ['json', 'jsonl', 'geojson'],
    csv: ['csv', 'tsv'],
    document: ['docx', 'doc', 'pptx', 'ppt', 'xlsx', 'xls', 'odt', 'ods', 'odp', 'epub', 'rtf'],
    archive: ['zip', 'jar', 'apk', 'cbz', 'xpi', 'vsix', '7z', 'tar', 'tgz', 'gz', 'rar'],
    text: ['txt', 'log', 'ini', 'cfg', 'conf', 'env', 'properties', 'gitignore'],
    code: ['xml', 'html', 'htm', 'css', 'scss', 'less', 'yaml', 'yml', 'toml', 'sql', 'rs', 'js', 'mjs', 'cjs', 'ts', 'tsx', 'jsx', 'py', 'java', 'kt', 'kts', 'c', 'h', 'cpp', 'hpp', 'cs', 'go', 'php', 'rb', 'sh', 'ps1', 'bat', 'gradle', 'slint', 'lock', 'vue', 'svelte', 'dart', 'lua', 'swift'],
  };
  for (const [kind, list] of Object.entries(groups)) {
    if (list.includes(ext)) return kind;
  }
  return 'other';
};

SN.fileVisual = function (entry) {
  const preview = entry.preview || 'other';
  switch (preview) {
    case 'image': return { icon: 'image', tone: 'tone-image' };
    case 'video': return { icon: 'video', tone: 'tone-video' };
    case 'audio': return { icon: 'audio', tone: 'tone-audio' };
    case 'pdf': return { icon: 'pdf', tone: 'tone-pdf' };
    case 'markdown':
    case 'text': return { icon: 'text', tone: 'tone-text' };
    case 'code': return { icon: 'code', tone: 'tone-code' };
    case 'json': return { icon: 'code', tone: 'tone-json' };
    case 'csv': return { icon: 'text', tone: 'tone-csv' };
    case 'archive': return { icon: 'archive', tone: 'tone-archive' };
    case 'document': return { icon: 'doc', tone: 'tone-doc' };
    case 'folder': return { icon: 'folder', tone: 'tone-folder' };
    default: return { icon: 'file', tone: 'tone-file' };
  }
};

// Fills every <span data-icon="..."> with its SVG (once per element).
SN.hydrateIcons = function (root) {
  SN.$$('[data-icon]', root || document).forEach((element) => {
    if (element.dataset.iconDone) return;
    element.innerHTML = SN.icon(element.dataset.icon);
    element.dataset.iconDone = '1';
  });
};

// --- popup menus -------------------------------------------------------
function fillMenu(host, items, close) {
  host.innerHTML = '';
  items.filter(Boolean).forEach((item) => {
    if (item.separator) {
      const line = document.createElement('div');
      line.className = 'menu-sep';
      host.appendChild(line);
      return;
    }
    const button = document.createElement('button');
    button.className = 'menu-item' + (item.danger ? ' danger' : '') + (item.disabled ? ' disabled' : '');
    button.disabled = !!item.disabled;
    button.innerHTML =
      (item.icon ? SN.icon(item.icon) : '') +
      '<span>' + SN.escape(item.label) + '</span>' +
      (item.hint ? '<span class="menu-hint">' + SN.escape(item.hint) + '</span>' : '');
    button.addEventListener('click', () => {
      close();
      if (item.action) item.action();
    });
    host.appendChild(button);
  });
}

function positionMenu(host, x, y) {
  host.style.left = '0px';
  host.style.top = '0px';
  host.classList.remove('hidden');
  const rect = host.getBoundingClientRect();
  const width = rect.width || 220;
  const height = rect.height || 200;
  const left = Math.max(8, Math.min(window.innerWidth - width - 8, x));
  const top = Math.max(8, Math.min(window.innerHeight - height - 8, y));
  host.style.left = Math.round(left) + 'px';
  host.style.top = Math.round(top) + 'px';
}

function openMenu(host, items, x, y) {
  const close = () => {
    host.classList.add('hidden');
    host.innerHTML = '';
    document.removeEventListener('pointerdown', outside, true);
    document.removeEventListener('keydown', onKey, true);
    window.removeEventListener('resize', close);
    window.removeEventListener('scroll', close, true);
  };
  const outside = (event) => {
    if (!host.contains(event.target)) close();
  };
  const onKey = (event) => {
    if (event.key === 'Escape') close();
  };
  fillMenu(host, items, close);
  positionMenu(host, x, y);
  setTimeout(() => document.addEventListener('pointerdown', outside, true), 0);
  document.addEventListener('keydown', onKey, true);
  window.addEventListener('resize', close);
  window.addEventListener('scroll', close, true);
  return close;
}

SN.popup = function (anchor, items) {
  const rect = anchor.getBoundingClientRect();
  const rtl = document.documentElement.dir === 'rtl';
  const x = rtl ? rect.left : rect.right - 220;
  return openMenu(document.getElementById('menu'), items, x, rect.bottom + 6);
};

SN.contextMenu = function (x, y, items) {
  return openMenu(document.getElementById('context'), items, x, y);
};
