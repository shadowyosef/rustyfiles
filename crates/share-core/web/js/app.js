// app.js - boot, login, theme, language, chrome and routing.
(function () {
  const st = () => SN.state.data;

  async function boot() {
    SN.i18n.init();
    SN.hydrateIcons();
    SN.upload.init();
    SN.browser.init();
    wireChrome();
    applyTheme(SN.store.get('theme', 'dark'));
    registerOffline();
    ensureDevice();
    try {
      const info = await SN.api.info();
      document.getElementById('login-name').textContent = info.name;
      document.getElementById('device-name').textContent = info.name;
      document.title = 'Shadow Share · ' + info.name;
      if (info.password) {
        const ok = await sessionValid();
        if (!ok) {
          showLogin();
          return;
        }
      }
      await enterApp();
    } catch (error) {
      if (error.pending) {
        showPending();
        return;
      }
      SN.browser.banner(SN.t('error.connection') + ' (' + error.message + ')', 'error');
    }
  }

  /// Stable per-browser id for the approval mode.
  function ensureDevice() {
    if (/(^|;\s*)sn_device=/.test(document.cookie)) return;
    const id =
      window.crypto && crypto.randomUUID
        ? crypto.randomUUID()
        : Math.random().toString(36).slice(2) + Date.now().toString(36);
    document.cookie = 'sn_device=' + id + '; path=/; max-age=31536000; SameSite=Lax';
  }

  async function sessionValid() {
    try {
      await SN.api.session();
      return true;
    } catch (_) {
      return false;
    }
  }

  function showLogin() {
    setLoginMode(false);
  }

  function showPending() {
    setLoginMode(true);
  }

  let pendingTimer = null;

  function setLoginMode(pending) {
    document.getElementById('login').classList.remove('hidden');
    document.getElementById('login-password').hidden = pending;
    document.querySelector('#login-form button[type="submit"]').hidden = pending;
    document.querySelector('#login-form p.muted').hidden = pending;
    document.getElementById('login-pending').classList.toggle('hidden', !pending);
    clearTimeout(pendingTimer);
    if (pending) {
      pendingTimer = setTimeout(retryPending, 3000);
    } else {
      setTimeout(() => document.getElementById('login-password').focus(), 50);
    }
  }

  async function retryPending() {
    try {
      await enterApp();
    } catch (_) {
      // The unauthorized hook re-arms the timer.
    }
  }

  async function enterApp() {
    const [session, roots] = await Promise.all([SN.api.session(), SN.api.roots()]);
    clearTimeout(pendingTimer);
    document.getElementById('login').classList.add('hidden');
    st().session = session;
    st().roots = roots.roots || [];
    document.getElementById('device-status').textContent = session.open
      ? (SN.i18n.lang === 'ar' ? 'مفتوح على الشبكة' : 'Open on the network')
      : (SN.i18n.lang === 'ar' ? 'محمي بكلمة مرور' : 'Password protected');
    document.getElementById('logout-btn').hidden = !!session.open;
    if (session.permissions && !session.permissions.includes('upload')) {
      SN.browser.banner(SN.t('banner.readonly'));
    }
    if (!st().roots.length) {
      SN.browser.banner(SN.i18n.lang === 'ar' ? 'ما في مجلد مشارك' : 'No shared folder', 'error');
      return;
    }
    routeFromHash(true);
  }

  function routeFromHash(force) {
    const route = SN.state.parseRoute();
    if (!route) {
      if (st().roots.length === 1) {
        SN.state.navigate(st().roots[0].id, '', true);
        SN.browser.load(st().roots[0].id, '');
      } else {
        SN.browser.showHome();
      }
      return;
    }
    if (!force && route.rootId === st().rootId && route.path === st().path && st().mode === 'browse') return;
    SN.browser.load(route.rootId, route.path);
  }

  function up() {
    if (st().mode === 'home') return;
    if (!st().path) {
      if (st().roots.length > 1) location.hash = '#/';
      return;
    }
    SN.state.navigate(st().rootId, SN.browser.parentOf(st().path));
  }

  function applyTheme(theme) {
    document.documentElement.dataset.theme = theme;
    SN.store.set('theme', theme);
    const button = document.getElementById('theme-toggle');
    if (button) button.querySelector('.ico').innerHTML = SN.icon(theme === 'dark' ? 'moon' : 'sun');
  }

  function wireChrome() {
    const search = document.getElementById('search');
    search.addEventListener('input', SN.debounce(() => SN.browser.search(search.value), 320));
    search.addEventListener('keydown', (event) => {
      if (event.key === 'Escape') {
        search.value = '';
        SN.browser.search('');
        search.blur();
      }
    });
    document.getElementById('search-clear').addEventListener('click', () => {
      search.value = '';
      SN.browser.search('');
    });

    document.getElementById('login-form').addEventListener('submit', async (event) => {
      event.preventDefault();
      const input = document.getElementById('login-password');
      const error = document.getElementById('login-error');
      error.hidden = true;
      try {
        await SN.api.login(input.value);
        input.value = '';
        await enterApp();
      } catch (failure) {
        error.hidden = false;
        error.textContent = failure.status === 429 ? SN.t('login.blocked') : SN.t('login.wrong');
      }
    });

    document.getElementById('theme-toggle').addEventListener('click', () => {
      applyTheme(document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark');
    });
    document.getElementById('lang-toggle').addEventListener('click', () => {
      SN.i18n.set(SN.i18n.lang === 'ar' ? 'en' : 'ar');
      if (st().session) enterApp();
    });
    document.getElementById('menu-btn').addEventListener('click', () => {
      document.body.classList.toggle('sidebar-open');
    });
    document.getElementById('logout-btn').addEventListener('click', async () => {
      await SN.api.logout().catch(() => {});
      location.reload();
    });

    document.getElementById('back-btn').addEventListener('click', () => history.back());
    document.getElementById('forward-btn').addEventListener('click', () => history.forward());
    document.getElementById('up-btn').addEventListener('click', up);
    document.getElementById('refresh-btn').addEventListener('click', () => SN.browser.reload());

    document.getElementById('view-toggle').addEventListener('click', () => {
      SN.state.setView(st().view === 'grid' ? 'list' : 'grid');
      applyView();
    });
    applyView();

    document.getElementById('sort-btn').addEventListener('click', (event) => {
      const current = st().sort;
      const arrow = st().dir === 'asc' ? ' ↑' : ' ↓';
      SN.popup(event.currentTarget, [
        { label: SN.t('sort.name') + (current === 'name' ? arrow : ''), icon: 'text', action: () => sortBy('name') },
        { label: SN.t('sort.size') + (current === 'size' ? arrow : ''), icon: 'archive', action: () => sortBy('size') },
        { label: SN.t('sort.date') + (current === 'date' ? arrow : ''), icon: 'clock', action: () => sortBy('date') },
        { label: SN.t('sort.type') + (current === 'type' ? arrow : ''), icon: 'code', action: () => sortBy('type') },
      ]);
    });

    document.getElementById('upload-btn').addEventListener('click', (event) => {
      SN.popup(event.currentTarget, [
        { label: SN.t('menu.uploadFiles'), icon: 'upload', action: () => document.getElementById('file-picker').click() },
        { label: SN.t('menu.uploadFolder'), icon: 'folderPlus', action: () => document.getElementById('folder-picker').click() },
        { label: SN.t('menu.camera'), icon: 'camera', action: () => document.getElementById('camera-picker').click() },
      ]);
    });

    document.getElementById('more-btn').addEventListener('click', (event) => {
      SN.popup(event.currentTarget, [
        { label: SN.t('menu.newFolder'), icon: 'folderPlus', action: newFolder },
        { label: SN.t('menu.sendText'), icon: 'text', action: sendText },
        { label: SN.t('action.refresh'), icon: 'refresh', action: () => SN.browser.reload() },
        { separator: true },
        {
          label: SN.t('menu.dav'),
          icon: 'link',
          action: async () => {
            if (await SN.copy(SN.api.davUrl())) SN.toast(SN.t('dav.opened'));
          },
        },
        {
          label: SN.t('menu.about'),
          icon: 'info',
          action: () =>
            SN.dialog({
              title: 'Shadow Share',
              text: SN.t('about.text') + '\n\nWebDAV: ' + SN.api.davUrl(),
            }),
        },
      ]);
    });

    document.getElementById('content').addEventListener('contextmenu', (event) => {
      if (event.target.closest('.entry')) return;
      event.preventDefault();
      if (st().mode !== 'browse') return;
      SN.contextMenu(event.clientX, event.clientY, [
        { label: SN.t('menu.newFolder'), icon: 'folderPlus', action: newFolder },
        { label: SN.t('menu.uploadFiles'), icon: 'upload', action: () => document.getElementById('file-picker').click() },
        { label: SN.t('menu.uploadFolder'), icon: 'folderPlus', action: () => document.getElementById('folder-picker').click() },
        { separator: true },
        { label: SN.t('action.refresh'), icon: 'refresh', action: () => SN.browser.reload() },
        { label: SN.t('action.selectAll'), icon: 'select', action: () => SN.browser.selectAll() },
      ]);
    });

    SN.$$('.side-item[data-nav]').forEach((button) => {
      button.addEventListener('click', () => {
        SN.$$('.side-item[data-nav]').forEach((item) => item.classList.toggle('active', item === button));
        const nav = button.dataset.nav;
        if (nav === 'home') {
          if (location.hash === '#/' || !location.hash) SN.browser.showHome();
          else location.hash = '#/';
        } else if (nav === 'recent') SN.browser.showRecent();
        else if (nav === 'sessions') SN.browser.showSessions();
        else if (st().rootId) SN.state.navigate(st().rootId, st().path);
        else if (st().roots.length) SN.state.navigate(st().roots[0].id, '');
        document.body.classList.remove('sidebar-open');
      });
    });

    window.addEventListener('hashchange', () => routeFromHash());
    // Keeps the listing fresh when files change on the sharing side.
    setInterval(() => {
      if (!document.hidden) SN.browser.refreshIfChanged();
    }, 5000);
    window.addEventListener('popstate', () => {
      if (!document.getElementById('viewer').classList.contains('hidden')) SN.viewer.close(true);
    });
    window.addEventListener('offline', () => SN.browser.banner(SN.t('banner.offline'), 'error'));
    window.addEventListener('online', () => SN.browser.reload());

    document.addEventListener('keydown', (event) => {
      const element = document.activeElement;
      const typing = element && /INPUT|TEXTAREA|SELECT/.test(element.tagName);
      const viewerOpen = !document.getElementById('viewer').classList.contains('hidden');
      if (typing) return;
      if (event.key === '/') {
        event.preventDefault();
        document.getElementById('search').focus();
      } else if (event.key === 'Backspace' && !viewerOpen) {
        event.preventDefault();
        up();
      } else if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'a' && !viewerOpen) {
        event.preventDefault();
        SN.browser.selectAll();
      } else if (event.key === 'Delete' && st().selection.size) {
        SN.browser.deletePaths(Array.from(st().selection));
      } else if (event.key === 'F5') {
        event.preventDefault();
        SN.browser.reload();
      }
    });

    SN.hooks.onUnauthorized = (data) => {
      if (data && data.pending) showPending();
      else if (!st().session) showLogin();
    };
  }

  function applyView() {
    document.getElementById('app').dataset.view = st().view;
    const toggle = document.getElementById('view-toggle');
    if (toggle) toggle.querySelector('.ico').innerHTML = SN.icon(st().view === 'grid' ? 'list' : 'grid');
  }

  /// The page works offline only in a secure context (HTTPS or localhost).
  function registerOffline() {
    if (!('serviceWorker' in navigator)) return;
    const secure =
      location.protocol === 'https:' ||
      ['localhost', '127.0.0.1'].includes(location.hostname);
    if (!secure) return;
    navigator.serviceWorker.register('/sw.js').catch(() => {});
  }

  function sortBy(key) {
    SN.state.setSort(key);
    SN.browser.render();
  }

  async function sendText() {
    const text = await SN.dialog({
      title: SN.t('menu.sendText'),
      input: true,
      value: '',
      okText: SN.t('action.ok'),
    });
    if (!text) return;
    const stamp = new Date().toISOString().slice(0, 19).replaceAll(':', '-');
    SN.upload.enqueue([new File([text], 'note-' + stamp + '.txt', { type: 'text/plain' })]);
  }

  async function newFolder() {    const name = await SN.dialog({
      title: SN.t('menu.newFolder'),
      input: true,
      value: '',
      okText: SN.t('action.ok'),
    });
    if (!name) return;
    const path = st().path ? st().path + '/' + name : name;
    try {
      await SN.api.mkdir(st().rootId, path);
      SN.browser.reload();
    } catch (error) {
      SN.toast(error.message, 'error');
    }
  }

  document.addEventListener('DOMContentLoaded', boot);
})();
