// Shows the notifications of Kepler while its page is closed. It keeps no page and no answer.
self.addEventListener('push', (event) => {
  let said = {};
  try {
    said = event.data ? event.data.json() : {};
  } catch {
    // A push nobody can read still says that something happened: a browser stops the ones that show nothing.
  }
  event.waitUntil(self.registration.showNotification(said.title || 'Kepler', { tag: said.id, icon: '/apple-touch-icon.png', body: 'Open Kepler to see it.' }));
});

self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  event.waitUntil(
    self.clients.matchAll({ type: 'window', includeUncontrolled: true }).then((pages) => {
      const page = pages.find((one) => new URL(one.url).origin === self.location.origin);
      if (!page) return self.clients.openWindow('/#inbox');
      // A page opened before the notifications were turned on is not ours to move: it only comes forward.
      return page.focus().then((front) => front.navigate('/#inbox')).catch(() => undefined);
    }),
  );
});
