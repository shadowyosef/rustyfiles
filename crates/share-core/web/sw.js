// sw.js - offline shell for the share page.
// Registered only on HTTPS or localhost, where service workers are allowed.
const CACHE = 'shadow-share-shell-v1';
const SHELL = [
  '/',
  '/app.css',
  '/icon.svg',
  '/manifest.webmanifest',
  '/js/i18n.js',
  '/js/utils.js',
  '/js/api.js',
  '/js/state.js',
  '/js/gestures.js',
  '/js/player.js',
  '/js/viewer.js',
  '/js/archive.js',
  '/js/upload.js',
  '/js/browser.js',
  '/js/app.js',
];

self.addEventListener('install', (event) => {
  event.waitUntil(
    caches
      .open(CACHE)
      .then((cache) => cache.addAll(SHELL))
      .then(() => self.skipWaiting())
  );
});

self.addEventListener('activate', (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) => Promise.all(keys.filter((key) => key !== CACHE).map((key) => caches.delete(key))))
      .then(() => self.clients.claim())
  );
});

self.addEventListener('fetch', (event) => {
  const request = event.request;
  if (request.method !== 'GET') return;
  const url = new URL(request.url);
  if (url.origin !== location.origin) return;
  // Live data and media always go to the network.
  if (/^\/(api|raw|archive|s|dav)\b/.test(url.pathname)) return;
  event.respondWith(
    caches.match(request).then((hit) => {
      if (hit) return hit;
      return fetch(request)
        .then((response) => {
          if (response.ok && response.type === 'basic') {
            const copy = response.clone();
            caches.open(CACHE).then((cache) => cache.put(request, copy));
          }
          return response;
        })
        .catch(() => (request.mode === 'navigate' ? caches.match('/') : Promise.reject()));
    })
  );
});
