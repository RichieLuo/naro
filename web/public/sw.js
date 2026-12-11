const cacheName = "narolink-shell-v205";
const shell = [
  "/",
  "/theme.js",
  "/app.js",
  "/app/agents.js",
  "/app/crypto.js",
  "/app/effort-wave.js",
  "/app/git.js",
  "/app/history-store.js",
  "/app/home-playground.js",
  "/app/markdown-preview.js",
  "/visualization-frame.html",
  "/app/models.js",
  "/app/remote-picker.js",
  "/app/routing.js",
  "/app/routing-monitor.js",
  "/app/run-indicator.js",
  "/app/scanner.js",
  "/app/session-surfaces.js",
  "/app/thinking-fidget.js",
  "/app/usage.js",
  "/smart-teams.js",
  "/i18n.json",
  "/style.css",
  "/smart-teams.css",
  "/manifest.webmanifest",
  "/icons/180.png",
  "/icons/192.png",
  "/icons/512.png",
  "/icons/brand-dark.png",
  "/providers/claude.png",
  "/providers/openai.png",
  "/providers/antigravity.png",
  "/providers/grok.png",
  "/providers/deepseek.png",
  "/providers/muse.png",
  "/qr-worker.js",
  "/vendor/jsqr.js",
  "/vendor/liquid-glass.css",
  "/vendor/liquid-glass.js",
];
self.addEventListener("install", event => {
  event.waitUntil(caches.open(cacheName).then(cache => cache.addAll(shell)).then(() => self.skipWaiting()));
});
self.addEventListener("activate", event => {
  event.waitUntil(caches.keys().then(keys => Promise.all(
    keys.filter(key => key.startsWith("narolink-shell-") && key !== cacheName).map(key => caches.delete(key))
  )).then(() => self.clients.claim()));
});
self.addEventListener("fetch", event => {
  if (event.request.method !== "GET" || !shell.includes(new URL(event.request.url).pathname)) return;
  event.respondWith(fetch(event.request).catch(() => caches.match(event.request)));
});
