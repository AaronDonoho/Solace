import { toList } from './gleam.mjs';

// Runs `act` in a stand-in browser whose clipboard takes text or refuses it.
// Gives back the text copied, the addresses asked and the messages sent.
export function with_browser(takes, act) {
  const [copied, asked, sent] = [[], [], []];
  const clipboard = {
    writeText: text => ({
      then(done, refused) {
        if (!takes) return refused();
        copied.push(text);
        done();
      },
    }),
  };
  const stand_ins = { navigator: { clipboard }, fetch: path => (asked.push(path), new Promise(() => {})) };
  const before = Object.keys(stand_ins).map(name => [name, Object.getOwnPropertyDescriptor(globalThis, name)]);
  for (const [name, value] of Object.entries(stand_ins))
    Object.defineProperty(globalThis, name, { value, configurable: true, writable: true });
  try {
    act(message => sent.push(message));
  } finally {
    for (const [name, descriptor] of before) {
      if (descriptor) Object.defineProperty(globalThis, name, descriptor);
      else delete globalThis[name];
    }
  }
  return [toList(copied), toList(asked), toList(sent)];
}
