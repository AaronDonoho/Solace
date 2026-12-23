// Runs `run`, which performs a page's effect, and returns what it did, one per
// line: each request it sent (none is answered) and each entry it logged.
export function recorded(run) {
  const log = [];
  const fetch = globalThis.fetch;
  globalThis.fetch = (path, options) => {
    log.push(`${options?.method ?? "GET"} ${path}`);
    return new Promise(() => {});
  };
  try {
    run((entry) => {
      log.push(entry);
    });
  } finally {
    globalThis.fetch = fetch;
  }
  return log.join("\n");
}
