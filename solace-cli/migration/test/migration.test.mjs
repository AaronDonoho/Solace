import { test, expect } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import * as board from '../build/dev/javascript/migration/migration.mjs';
import { perform } from '../build/dev/javascript/lustre/lustre/effect.mjs';
import { to_string } from '../build/dev/javascript/lustre/lustre/element.mjs';

const original = '/work/project';
const copy = '/work/solace-migration';
const state = (state, extra = {}) => ({ state, top: original, original: null, copy: null,
  step: null, candidates: [], report: null, blockers: [], undo: false, ...extra });
const report = { checked_at: "2026-10-04T18:00:00Z", current: false, checks: [
  { name: 'Coverage', status: 'verified', summary: 'Both projects copied', items: [{ text: 'app', status: null, detail: null }] },
  { name: 'Reconstruction', status: 'failed', summary: 'Unknown difference', items: [{ text: 'src/app.gleam', status: 'failed', detail: '- old\n+ <script>new</script>' }] },
  { name: 'Builds and tests', status: 'not checked', summary: 'No check commands', items: [{ text: 'No commands to check your app', status: 'not checked' }] },
  { name: 'Paths', status: 'out of date', summary: 'Copy changed', items: [{ text: 'Script', status: 'not checked', detail: 'Review manually' }] },
] };

test('the browser check fails and says what to install when Chromium is missing', () => {
  const browsers = mkdtempSync(join(tmpdir(), 'migration-no-browser-'));
  try {
    const { status, stdout, stderr } = spawnSync('python3', [join(import.meta.dir, 'browser.py')],
      { encoding: 'utf8', env: { ...process.env, PLAYWRIGHT_BROWSERS_PATH: browsers } });
    expect(status).toBe(1);
    expect(stderr).toContain('`playwright install chromium`');
    expect(stdout).not.toContain('passed');
  } finally {
    rmSync(browsers, { recursive: true, force: true });
  }
});

test('migration states, report, confirmations and recovery use the root HTTP API', async () => {
  const saved = Object.fromEntries(['fetch', 'setTimeout', 'clearTimeout', 'EventSource', 'confirm', 'location'].map(k => [k, Object.getOwnPropertyDescriptor(globalThis, k)]));
  const requests = [], timers = [], confirmations = [];
  let timerId = 0;
  let reloads = 0, accept = false, offline = false;
  let migration = state('available', { candidates: [{ dir: '.', name: 'app' }, { dir: 'web', name: 'web' }] });
  let postReply = { code: 'E7020', message: 'A migration already exists' };
  let model;
  const noop = () => {};
  const execute = effect => perform(effect, dispatch, noop, noop, noop, noop, noop, noop);
  const dispatch = msg => { let effect; [model, effect] = board.update(model, msg); execute(effect); };
  const html = () => to_string(board.view(model));
  // One section's own span in the page's string, nested sections included.
  const section = cls => {
    const page = html();
    const start = page.indexOf(`<section class="${cls}"`);
    if (start < 0) throw new Error(`no section.${cls} on the page`);
    let depth = 0, i = page.indexOf('>', start) + 1;
    for (;;) {
      const open = page.indexOf('<section', i);
      const close = page.indexOf('</section>', i);
      if (close < 0) throw new Error(`section.${cls} never closes`);
      if (open >= 0 && open < close) { depth++; i = open + 8; continue; }
      if (depth === 0) return page.slice(start, close + 10);
      depth--; i = close + 10;
    }
  };
  const until = async predicate => {
    for (let i = 0; i < 100; i++) { if (predicate()) return; await Bun.sleep(5); }
    throw new Error('Migration did not reach expected state: ' + html());
  };
  const poll = async () => {
    expect(timers).toHaveLength(1);
    timers.shift().callback();
    await until(() => timers.length === 1);
  };
  const posts = () => requests.filter(r => r.method === 'POST');
  Object.defineProperty(globalThis, 'location', { configurable: true, value: { pathname: '/', reload() { reloads++; } } });
  globalThis.confirm = question => { confirmations.push(question); return accept; };
  globalThis.setTimeout = (callback, ms) => { expect(ms).toBe(model.migration[0]?.state === "running" ? 1000 : 5000); const id = ++timerId; timers.push({ id, callback }); return id; };
  globalThis.clearTimeout = id => { const i = timers.findIndex(timer => timer.id === id); if (i >= 0) timers.splice(i, 1); };
  globalThis.EventSource = class { addEventListener() {} };
  globalThis.fetch = async (path, options) => {
    requests.push({ path, method: options.method, body: options.body && JSON.parse(options.body) });
    if (path === '/migration') {
      if (offline) throw new Error('Server restarting');
      return Response.json(migration);
    }
    if (path.startsWith('/migration/')) return Response.json(postReply, { status: postReply.code ? 409 : 200 });
    if (path === '/projects') return Response.json({ workspace: true,
      projects: [{ dir: 'web', name: 'web', base: '/p/web' }],
      found: [{ dir: 'old', name: 'old', imported: false, member: false }, { dir: 'stored', name: 'stored', imported: true, member: false }] });
    return Response.json(path.endsWith('/workflow') ? { columns: [] } : []);
  };
  try {
    let effect; [model, effect] = board.init(); execute(effect);
    await until(() => model.migration[0]?.state && timers.length);
    expect(requests.some(r => r.path === '/migration' && r.method === 'GET')).toBe(true);
    expect(html()).toContain('Migrate this project');
    expect(html()).toContain('<section class="bring-in"><h2>Bring in an existing project</h2>');
    expect(section('migration')).not.toMatch(/<h2/);
    // A page without that section fails the check instead of passing it empty.
    expect(() => section('absent')).toThrow('no section.absent on the page');
    dispatch(new board.ToggleMigration());
    expect(html()).toContain('<h3 id="migration-title">Migrate this project</h3>');
    // The span reaches the dialog nested inside the section, not just its opening tag.
    expect(section('migration')).toContain('<h3 id="migration-title">Migrate this project</h3>');
    expect(html().match(/<input(?=[^>]*type="checkbox")(?=[^>]*checked)[^>]*>/g)).toHaveLength(2);
    expect(html()).toContain('Your folder isn&#39;t changed');
    expect(html()).toContain('compares the results');
    dispatch(new board.MigrationProject('.', false));
    dispatch(new board.MigrationProject('web', false));
    expect(html()).toMatch(/disabled[^>]*>Make the copy<\/button>/);
    dispatch(new board.MigrationAction('start'));
    expect(posts()).toHaveLength(0);
    dispatch(new board.MigrationProject('web', true));
    dispatch(new board.MigrationSmoke('  bun run smoke\r\n\n gleam test  \n'));
    dispatch(new board.MigrationAction('start'));
    dispatch(new board.MigrationAction('start'));
    await until(() => !model.migration_busy);
    expect(posts()).toHaveLength(1);
    expect(posts()[0]).toEqual({ path: '/migration/start', method: 'POST', body: { projects: ['web'], smoke: ['bun run smoke', 'gleam test'] } });
    expect(html()).toContain('E7020: A migration already exists');
    expect(model.migration_open).toBe(true);
    postReply = { state: 'running' };
    dispatch(new board.MigrationAction('start'));
    await until(() => !model.migration_busy);
    expect(html()).toContain('Waiting for the server');
    expect(html()).not.toContain('role="dialog"');
    // A GET started before the POST must not reload with its stale response.
    [model] = board.update(model, new board.MigrationLoaded(model.migration_generation - 1, JSON.stringify(migration)));
    expect(reloads).toBe(0);
    offline = true; await poll(); await poll();
    expect(reloads).toBe(0);
    expect(html()).toContain('<h3>Migrating</h3>');
    offline = false;
    migration = state('running', { step: 'Building the baseline', original, copy });
    await poll();
    expect(html()).toContain('Building the baseline');
    expect(reloads).toBe(0);
    migration = state('in_progress', { top: copy, original, copy, report, blockers: ['Reconstruction failed', 'Paths out of date'] });
    await poll();
    expect(reloads).toBe(1);
    expect(html()).toContain(copy);
    expect(html()).toContain(original);
    expect(html()).toContain('What Solace checked');
    for (const words of ['fine', 'a problem', 'worth a look']) expect(html()).toContain('aria-label="' + words + '"');
    expect(html()).toContain('The copy changed after these checks ran');
    expect(html()).toContain('Both projects copied');
    expect(html()).toContain('Last checked ' + report.checked_at);
    expect(html()).toContain('<summary>Show details</summary><pre');
    expect(html()).toContain('&lt;script&gt;new&lt;/script&gt;');
    expect(html()).toContain('Reconstruction failed');
    expect(html()).toMatch(/disabled[^>]*>Switch to the copy<\/button>/);
    const blockedPosts = posts().length;
    dispatch(new board.MigrationAction('adopt'));
    expect(posts()).toHaveLength(blockedPosts);
    expect(confirmations).toHaveLength(0);
    migration = { ...migration, blockers: [], report: { ...report, current: true, checks: report.checks.filter(c => ['verified', 'not checked'].includes(c.status)) } };
    await poll();
    dispatch(new board.MigrationAction('adopt'));
    expect(posts()).toHaveLength(blockedPosts);
    expect(confirmations.at(-1)).toContain('Worth a look first:\n• No commands to check your app');
    expect(confirmations.at(-1)).toContain(original + '.pre-solace');
    expect(confirmations.at(-1)).toContain('the copy takes its place');
    accept = true;
    postReply = { code: 'E7022', message: 'Original changed:\nsrc/app.gleam\nnotes.txt' };
    dispatch(new board.MigrationAction('adopt'));
    await until(() => !model.migration_busy);
    expect(html()).toContain('E7022: Original changed:\nsrc/app.gleam\nnotes.txt');
    postReply = { state: 'running' };
    dispatch(new board.MigrationAction('recheck'));
    await until(() => !model.migration_busy);
    await poll(); // Recheck finishes without changing top.
    expect(reloads).toBe(2);
    dispatch(new board.MigrationAction('adopt'));
    await until(() => !model.migration_busy);
    migration = state('adopted', { original, undo: true });
    await poll();
    expect(reloads).toBe(3);
    expect(html()).toContain(original + '.pre-solace');
    expect(html()).toContain('Switch back');
    expect(html()).toContain('../solace-migration');
    expect(html()).not.toContain('../solace-snapshot');
    const adopted = model;
    dispatch(new board.DismissMigration());
    expect(html()).not.toContain('Switch back');
    model = adopted;
    accept = false;
    const beforeUndo = posts().length;
    dispatch(new board.MigrationAction('undo'));
    expect(posts()).toHaveLength(beforeUndo);
    expect(confirmations.at(-1)).toContain('with any work done in it since');
    accept = true;
    dispatch(new board.MigrationAction('undo'));
    await until(() => !model.migration_busy);
    migration = state('none'); await poll();
    expect(reloads).toBe(4);
    expect(html()).not.toContain('trying Solace on a copy');
    migration = state('in_progress', { top: copy, original, copy }); await poll();
    expect(html()).toContain('The checks haven&#39;t run yet');
    accept = false;
    const beforeAbandon = posts().length;
    dispatch(new board.MigrationAction('abandon'));
    expect(posts()).toHaveLength(beforeAbandon);
    expect(confirmations.at(-1)).toContain('Delete the copy at ' + copy);
    expect(confirmations.at(-1)).toContain('Your original folder at ' + original + ' stays as it is');
    accept = true;
    dispatch(new board.MigrationAction('abandon'));
    await until(() => !model.migration_busy);
    migration = state('running', { top: original, original, copy }); await poll();
    expect(reloads).toBe(5); // A changed top alone is sufficient to reload.
    migration = state('available', { error: 'E7022 Original changed: notes.txt' }); await poll();
    expect(html()).toContain('E7022 Original changed: notes.txt');
    expect(posts().map(r => r.path)).toContain('/migration/abandon');
    expect(posts().map(r => r.path)).toContain('/migration/undo');
    expect(requests.filter(r => r.path.includes('migration')).every(r => r.path.startsWith('/migration'))).toBe(true);
  } finally {
    for (const [key, descriptor] of Object.entries(saved)) {
      if (descriptor) Object.defineProperty(globalThis, key, descriptor); else delete globalThis[key];
    }
  }
});

test('migration transport ignores a project contract-view prefix', async () => {
  const oldLocation = Object.getOwnPropertyDescriptor(globalThis, 'location');
  const oldFetch = globalThis.fetch;
  const requests = [];
  try {
    Object.defineProperty(globalThis, 'location', { configurable: true, value: { pathname: '/p/web/view' } });
    globalThis.fetch = async path => { requests.push(path); return Response.json({}); };
    const { request } = await import('../src/api.mjs?migration-root-test');
    for (const [path, method] of [['/migration', 'GET'], ['/migration/start', 'POST'], ['/graph', 'GET']]) {
      await new Promise(resolve => request(path, method, '{}', resolve));
    }
    expect(requests).toEqual(['/migration', '/migration/start', '/graph']);
  } finally {
    globalThis.fetch = oldFetch;
    if (oldLocation) Object.defineProperty(globalThis, 'location', oldLocation); else delete globalThis.location;
  }
});

test('migration decodes load-time states and timestamps without a report', () => {
  for (const [value, visible] of [
    [state('none'), ''],
    [state('available'), 'Migrate this project'],
    [state('running', { step: 'Copying files' }), 'Copying files'],
    [state('in_progress', { original, copy }), 'The checks haven&#39;t run yet'],
    [state('adopted', { original, undo: false }), ''],
  ]) {
    let [model] = board.init();
    [model] = board.update(model, new board.MigrationLoaded(0, JSON.stringify(value)));
    expect(model.migration[0].state).toBe(value.state);
    const html = to_string(board.view(model));
    if (visible) expect(html).toContain(visible);
    else expect(html).not.toContain('trying Solace on a copy');
  }
  for (const checked_at of ['1728000000', 1728000000]) {
    let [model] = board.init();
    [model] = board.update(model, new board.MigrationLoaded(0, JSON.stringify(state('in_progress', {
      original, copy, report: { ...report, checked_at },
    }))));
    expect(to_string(board.view(model))).toContain('Last checked ' + new Date(1728000000000).toLocaleString());
  }
});

test('shared Lustre init result gives each element its own poll timer', async () => {
  const saved = Object.fromEntries(['fetch', 'setTimeout', 'clearTimeout']
    .map(key => [key, Object.getOwnPropertyDescriptor(globalThis, key)]));
  const timers = new Map();
  const requests = [];
  let nextTimer = 0;
  const noop = () => {};
  const [initialModel, startup] = board.init(); // Lustre reuses this pair for every element.
  const models = [initialModel, initialModel];
  const run = (index, effect) => perform(effect, dispatchers[index], noop, noop, noop, noop, noop, noop);
  const dispatchers = [0, 1].map(index => msg => {
    let effect;
    [models[index], effect] = board.update(models[index], msg);
    run(index, effect);
  });
  const until = async predicate => {
    for (let i = 0; i < 100; i++) { if (predicate()) return; await Bun.sleep(5); }
    throw new Error('Both migration instances did not start polling');
  };
  globalThis.setTimeout = (callback, ms) => {
    expect(ms).toBe(1000);
    const id = ++nextTimer;
    timers.set(id, callback);
    return id;
  };
  globalThis.clearTimeout = id => timers.delete(id);
  globalThis.fetch = async path => {
    // The projects list loads beside the migration; this test follows only the migration.
    if (path === '/projects') return Response.json({ workspace: false, projects: [], found: [] });
    requests.push(path);
    return Response.json(state('running', { step: 'Copying files', original, copy }));
  };
  try {
    run(0, startup);
    run(1, startup);
    await until(() => timers.size === 2);
    expect(requests).toEqual(['/migration', '/migration']);
    expect(models[0].migration_poll_id).not.toBe(0);
    expect(models[0].migration_poll_id).not.toBe(models[1].migration_poll_id);

    dispatchers[0](new board.MigrationDisconnected());
    expect(timers.size).toBe(1);
    const [remainingId, remaining] = [...timers.entries()][0];
    timers.delete(remainingId);
    remaining();
    await until(() => requests.length === 3 && timers.size === 1);
    expect(requests[2]).toBe('/migration');
    dispatchers[1](new board.MigrationDisconnected());
    expect(timers.size).toBe(0);
  } finally {
    for (const [key, descriptor] of Object.entries(saved)) {
      if (descriptor) Object.defineProperty(globalThis, key, descriptor); else delete globalThis[key];
    }
  }
});

test('disconnect cancels polling and ignores late replies; reconnect starts one chain', async () => {
  const saved = Object.fromEntries(['fetch', 'setTimeout', 'clearTimeout', 'location']
    .map(key => [key, Object.getOwnPropertyDescriptor(globalThis, key)]));
  const requests = [];
  const timers = new Map();
  let nextTimer = 0, reloads = 0, model;
  const noop = () => {};
  const run = effect => perform(effect, dispatch, noop, noop, noop, noop, noop, noop);
  const dispatch = msg => { let effect; [model, effect] = board.update(model, msg); run(effect); };
  const until = async predicate => {
    for (let i = 0; i < 100; i++) { if (predicate()) return; await Bun.sleep(5); }
    throw new Error('Migration lifecycle did not reach expected state');
  };
  globalThis.setTimeout = (callback, ms) => {
    expect([1000, 5000]).toContain(ms);
    const id = ++nextTimer;
    timers.set(id, callback);
    return id;
  };
  globalThis.clearTimeout = id => timers.delete(id);
  // The projects list loads beside the migration; this test follows only the migration.
  globalThis.fetch = path => path === '/projects'
    ? Promise.resolve(Response.json({ workspace: false, projects: [], found: [] }))
    : new Promise(resolve => requests.push({ path, resolve }));
  Object.defineProperty(globalThis, 'location', {
    configurable: true, value: { reload() { reloads++; } },
  });
  const reply = (index, value) => requests[index].resolve(Response.json(value));
  const running = state('running', { step: 'Copying files', original, copy });
  try {
    let effect; [model, effect] = board.init(); run(effect);
    expect(requests.map(request => request.path)).toEqual(['/migration']);
    dispatch(new board.MigrationConnected());
    expect(requests).toHaveLength(1); // first connection keeps init's GET
    reply(0, running);
    await until(() => timers.size === 1);
    const canceled = [...timers.values()][0];
    dispatch(new board.MigrationDisconnected());
    expect(timers.size).toBe(0);
    canceled(); // a timer already queued by the browser is inert
    await Bun.sleep(5);
    expect(requests).toHaveLength(1);
    expect(reloads).toBe(0);

    dispatch(new board.MigrationConnected());
    expect(requests).toHaveLength(2);
    reply(1, running);
    await until(() => timers.size === 1);
    const [nextId, next] = [...timers.entries()][0];
    timers.delete(nextId);
    next(); // trigger a GET, then disconnect before it replies
    await until(() => requests.length === 3);
    dispatch(new board.MigrationDisconnected());
    reply(2, state('in_progress', { top: copy, original, copy }));
    await Bun.sleep(5);
    expect(timers.size).toBe(0);
    expect(reloads).toBe(0);

    dispatch(new board.MigrationConnected());
    expect(requests).toHaveLength(4);
    reply(3, running);
    await until(() => timers.size === 1);
    expect(reloads).toBe(0);
  } finally {
    for (const [key, descriptor] of Object.entries(saved)) {
      if (descriptor) Object.defineProperty(globalThis, key, descriptor); else delete globalThis[key];
    }
  }
});

test('the projects section sends only the requests its buttons make', async () => {
  const saved = Object.fromEntries(['fetch', 'setTimeout', 'clearTimeout'].map(k => [k, Object.getOwnPropertyDescriptor(globalThis, k)]));
  const projects = { workspace: true, projects: [{ dir: 'a/b', name: 'ab', base: '' }],
    found: [{ dir: 'c/d', name: 'cd', imported: true, member: false }, { dir: 'e/f', name: 'ef', imported: false, member: false }] };
  const sent = [];
  globalThis.setTimeout = () => 0;
  globalThis.clearTimeout = () => {};
  globalThis.fetch = async (path, opts) => {
    if (path === '/migration') return Response.json(state('available'));
    sent.push([opts?.method ?? 'GET', path, opts?.body ? JSON.parse(opts.body) : null]);
    return Response.json(opts?.method === 'GET' && path === '/projects' ? projects : {});
  };
  let model;
  const html = () => to_string(board.view(model));
  const noop = () => {};
  const run = effect => perform(effect, dispatch, noop, noop, noop, noop, noop, noop);
  const dispatch = msg => { let effect; [model, effect] = board.update(model, msg); run(effect); };
  const settle = () => Bun.sleep(10);
  try {
    let effect; [model, effect] = board.init(); run(effect);
    await settle();
    expect(sent).toEqual([['GET', '/projects', null]]);
    // An imported project that isn't a member joins; anything else sends nothing.
    dispatch(new board.AddProject('c/d'));
    dispatch(new board.AddProject('e/f'));
    dispatch(new board.AddProject('z/z'));
    await settle();
    expect(sent[1]).toEqual(['POST', '/projects', { dir: 'c/d' }]);
    expect(sent.length).toBe(2);
    // The new-project form shows both languages and posts what it holds.
    const form = html();
    expect(form).toContain('<option value="gleam">Gleam</option>');
    expect(form).toContain('<option value="rust">Rust</option>');
    expect(form).toContain('Runs on');
    dispatch(new board.ProjectName('new'));
    dispatch(new board.ProjectDir('newdir'));
    dispatch(new board.ProjectTarget('javascript'));
    dispatch(new board.CreateProject());
    await settle();
    expect(sent[2]).toEqual(['POST', '/projects/new', { name: 'new', dir: 'newdir', language: 'gleam', target: 'javascript' }]);
    // A Rust package has no target choice.
    dispatch(new board.ProjectLanguage('rust'));
    await settle();
    expect(html()).not.toContain('Runs on');
    dispatch(new board.CreateProject());
    await settle();
    expect(sent[3]).toEqual(['POST', '/projects/new', { name: 'new', dir: 'newdir', language: 'rust' }]);
    // Remove asks first whether to keep the files; deleting them needs the project's name.
    dispatch(new board.RemoveProject('a/b'));
    dispatch(new board.RemoveOnly());
    await settle();
    expect(sent[4]).toEqual(['DELETE', '/projects/a%2Fb', {}]);
    dispatch(new board.RemoveProject('a/b'));
    dispatch(new board.RemoveFiles());
    dispatch(new board.RemoveTyped('wrong'));
    dispatch(new board.RemoveDelete());
    await settle();
    expect(sent.length).toBe(5);
    dispatch(new board.RemoveTyped('a/b'));
    dispatch(new board.RemoveDelete());
    await settle();
    expect(sent[5]).toEqual(['DELETE', '/projects/a%2Fb', { delete: true, name: 'a/b' }]);
    // Cancel closes the dialog, so RemoveOnly then sends nothing.
    dispatch(new board.RemoveProject('a/b'));
    dispatch(new board.RemoveCancel());
    dispatch(new board.RemoveOnly());
    await settle();
    expect(sent.length).toBe(6);
  } finally {
    for (const [key, descriptor] of Object.entries(saved)) {
      if (descriptor) Object.defineProperty(globalThis, key, descriptor); else delete globalThis[key];
    }
  }
});
