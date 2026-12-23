// Each signed-in agent program's plan usage, as `GET /plan-usage` answers it.
// A request that gets no answer at all is an empty reply.
export function load_plan_usage(receive) {
  fetch('/plan-usage', { cache: 'no-store' })
    .then((response) => response.text())
    .then(receive, () => receive(''));
}

export function every(ms, callback) {
  setInterval(callback, ms);
}

// Seconds since the epoch, as the server gives a limit's reset.
export function now() {
  return Math.floor(Date.now() / 1000);
}
