// Tells the server which page the human was shown, for its record of use. A
// report that gets no answer changes nothing.
export function page_shown(page) {
  fetch('/pages/shown', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ page }),
    keepalive: true,
  }).catch(() => {});
}
