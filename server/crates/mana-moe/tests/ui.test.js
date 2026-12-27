'use strict';

// Run with node --test tests/ui.test.js. Exercise the embedded scripts with the
// isolated preview RPC and just the DOM operations needed by these workflows.
const test = require('node:test');
const assert = require('node:assert/strict');
const {readFileSync} = require('node:fs');
const {join} = require('node:path');
const {createContext, runInContext} = require('node:vm');

async function preview(page = 'server') {
  const nodes = new Map();
  function get(key) {
    if (!nodes.has(key)) nodes.set(key, {
      dataset: {}, children: [], addEventListener() {}, focus() {}, setAttribute() {},
    });
    return nodes.get(key);
  }
  const dialog = get('dialog');
  dialog.showModal = () => dialog.open = true;
  dialog.close = value => {
    dialog.open = false;
    dialog.returnValue = value;
    dialog.onclose();
  };
  get('#current-relay-token').reportValidity = function() { return !!this.value; };
  const relayToken = {dataset: {field: 'relay.token'}, querySelector: get, scrollIntoView() {}};
  const app = createContext({
    window: {}, location: {search: '?mock=1&page=' + page}, URL, URLSearchParams, structuredClone,
    document: {
      documentElement: get('html'), images: [], fonts: {}, addEventListener() {},
      querySelector: get, querySelectorAll: key => key === '[data-field]' ? [relayToken] : [],
    },
    matchMedia: () => get('media'), requestAnimationFrame: paint => paint(),
    setInterval() {}, setTimeout() {}, clearTimeout() {},
  });
  for (const filename of ['mock.js', 'app.js']) {
    runInContext(readFileSync(join(__dirname, '../ui', filename), 'utf8'), app, {filename});
  }
  await new Promise(setImmediate);
  assert.equal(get('html').dataset.ready, 'true');
  const rpc = app.window.mockRpc;
  const calls = [];
  app.window.mockRpc = (method, params) => {
    calls.push({method, params: structuredClone(params)});
    return rpc(method, params);
  };
  return {app, get, rpc, sent: method => calls.filter(c => c.method === method).map(c => c.params)};
}

test('ntfy confirms an offline address change, re-enabling, and each test', async () => {
  const {app, get, sent} = await preview();
  const url = 'https://other.example/ntfy';
  app.update('ntfy.mode', 'off');
  app.update('ntfy.server_url', url);
  async function confirm(testOnly, button) {
    const pending = app.save(testOnly);
    assert.ok(get('dialog').open);
    assert.ok(get('#detail').textContent.includes(url));
    get(button).onclick();
    await pending;
  }
  await confirm(false, '#cancel');
  assert.equal(sent('save_config').length, 0);
  await confirm(false, '#accept');
  app.update('ntfy.mode', 'always');
  await confirm(false, '#accept');
  assert.deepEqual(sent('save_config'), [
    {ntfy: {mode: 'off', server_url: url}}, {ntfy: {mode: 'always'}},
  ]);
  app.update('relay.url', 'https://unrelated.example');
  await confirm(true, '#cancel');
  await confirm(true, '#accept');
  assert.deepEqual(sent('test_ntfy'), [{ntfy: {server_url: url, token: '••••••••', topic: '••••••••'}}]);
});

test('a switched relay needs a new token and a one-use target credential', async () => {
  const {app, get, sent} = await preview();
  app.update('relay.url', 'https://other.example');
  await app.syncRelay();
  await app.save(false);
  assert.equal(sent('sync_relay_token').length + sent('save_config').length, 0);
  app.update('relay.token', 'replacement-token-for-preview');
  const current = get('#current-relay-token');
  const pending = app.syncRelay();
  assert.equal(current.hidden, false);
  get('#accept').onclick();
  assert.ok(get('dialog').open);
  current.value = 'EXAMPLE';
  get('#accept').onclick();
  await pending;
  assert.equal(current.value, '');
  assert.equal(sent('sync_relay_token')[0].current_relay_token, 'EXAMPLE');
  assert.deepEqual(Object.keys(sent('save_config')[0]), ['relay']);
  app.update('relay.url', 'https://other.example/');
  const repeat = app.syncRelay();
  assert.equal(current.hidden, true);
  get('#accept').onclick();
  await repeat;
  assert.equal('current_relay_token' in sent('sync_relay_token')[1], false);
});

test('quiet hours preserve concurrent edits and legacy quota IDs appear once', async () => {
  const {app, rpc, sent} = await preview('rules');
  await rpc('save_config', {rules: {quiet_hours: {end: '09:15'}}});
  app.update('rules.quiet_hours.start', '02:30');
  await app.save(false);
  assert.deepEqual(sent('save_config'), [{rules: {quiet_hours: {start: '02:30'}}}]);
  assert.equal((await rpc('get_config')).rules.quiet_hours.end, '09:15');
  const id = 'codex:codex:secondary:10080';
  app.update('rules.excluded_windows', [id.slice(6), id, id]);
  assert.deepEqual([...app.excludedWindows()], [id]);
  assert.ok(!app.exclusions().includes('value="' + id + '"'));
});

test('stale refreshes and log failures leave the latest service status intact', async () => {
  const {app, get, rpc} = await preview();
  const older = await rpc('get_overview');
  older.daemon.status = 'stopped';
  for (const staleError of [true, false]) {
    let finish;
    app.window.mockRpc = () => new Promise((resolve, reject) => {
      finish = () => staleError ? reject(Error('old request')) : resolve(older);
    });
    const pending = app.refresh();
    app.window.mockRpc = rpc;
    await app.refresh();
    finish();
    await pending;
    assert.match(get('#status').innerHTML, /运行中/);
  }
  app.window.mockRpc = async (method, params) => {
    if (method === 'tail_logs') throw Error('unreadable');
    return rpc(method, params);
  };
  await app.navigate('logs');
  await app.poll();
  assert.match(get('#toast').textContent, /读取日志失败/);
  assert.match(get('#status').innerHTML, /运行中/);
});

test('tray navigation is delivered after a pending save or page transition', async () => {
  const {app, get} = await preview();
  for (const work of [() => app.applyChanges(async () => {}), () => app.navigate('rules')]) {
    const pending = work();
    app.window.showPage('pairing');
    await pending;
    await new Promise(setImmediate);
    assert.equal(get('#content').dataset.page, 'pairing');
  }
});
