'use strict';

// Run with node --test tests/ui.test.js. Exercise the embedded scripts with the
// isolated preview RPC and just the DOM operations needed by these workflows.
const test = require('node:test');
const assert = require('node:assert/strict');
const {readFileSync} = require('node:fs');
const {join} = require('node:path');
const {createContext, runInContext} = require('node:vm');

async function preview(page = 'server', window = {}) {
  const nodes = new Map();
  function get(key) {
    if (!nodes.has(key)) nodes.set(key, {
      dataset: {}, children: [], addEventListener() {}, focus() {}, setAttribute() {},
    });
    return nodes.get(key);
  }
  const html = readFileSync(join(__dirname, '../ui/index.html'), 'utf8');
  get('#pairing-notice').innerHTML = html.match(/<template id="pairing-notice">([\s\S]*?)<\/template>/)[1];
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
    window, location: {search: '?mock=1&page=' + page}, URL, URLSearchParams, structuredClone,
    Date: class extends Date {}, crypto: require('node:crypto').webcrypto, btoa,
    navigator: {clipboard: {writeText() {}}},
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

function click(app, action) {
  return app.click({dataset: {action}, closest() {}});
}

test('pairing shares one short-lived code across addresses and refreshes it on demand', async () => {
  const {app, get, sent, rpc} = await preview('pairing');
  const content = get('#content');
  assert.match(content.innerHTML, /一次性配对码（5 分钟内有效，不含长期令牌，扫码兑换一次即失效）/);
  assert.match(content.innerHTML, /刷新配对码/);
  async function link(index) {
    get('#address').value = String(index);
    await click(app, 'copyLink');
    const url = new URL(sent('copy_to_clipboard').at(-1).text);
    assert.equal(url.protocol + '//' + url.host, 'manamoe://pair');
    assert.equal(url.searchParams.get('v'), '2');
    assert.match(url.searchParams.get('code'), /^[\w-]{43}$/);
    assert.equal(url.searchParams.has('token'), false);
    assert.equal(url.searchParams.get('name'), 'MY-PC');
    return url.searchParams;
  }
  const first = await link(0);
  await click(app, 'next');
  const other = await link(1);
  assert.notEqual(first.get('lan'), other.get('lan'));
  assert.equal(first.get('code'), other.get('code'));
  assert.equal(first.get('exp'), other.get('exp'));
  assert.equal(first.get('remote'), 'https://relay.example.com');
  assert.equal(sent('get_pairing').length, 0);
  await rpc('save_config', {relay: {enabled: false}});
  app.Date.now = () => Number(first.get('exp')) * 1000;
  await click(app, 'reload');
  assert.equal(sent('get_pairing').length, 1);
  assert.match(content.innerHTML, /value="1" selected/);
  const fresh = await link(1);
  assert.notEqual(first.get('code'), fresh.get('code'));
  assert.equal(Number(fresh.get('exp')), Number(first.get('exp')) + 300);
  assert.equal(fresh.has('remote'), false);
});

test('expired pairing codes cannot be shown or copied, including on tray resume', async () => {
  const {app, get, sent} = await preview('pairing');
  get('#address').value = '0';
  for (const expire of [() => click(app, 'copyLink'), () => app.tick(), () => {
    app.window.setWindowVisible(false);
    app.window.setWindowVisible(true);
  }]) {
    assert.match(get('#content').innerHTML, /配对二维码/);
    const expired = app.Date.now() + 300000;
    app.Date.now = () => expired;
    await expire();
    assert.match(get('#content').innerHTML, /配对码已过期/);
    assert.doesNotMatch(get('#content').innerHTML, /配对二维码|copyLink/);
    assert.equal(sent('copy_to_clipboard').length, 0);
    await click(app, 'reload');
  }
});

test('pairing failure or a token-bearing link clears the old QR and allows retry', async () => {
  const {app, get, rpc} = await preview('pairing');
  const invalid = await rpc('get_pairing');
  invalid.candidates[0].uri += '&token=EXAMPLE';
  for (const failure of [async () => { throw Error('unavailable'); }, async () => invalid]) {
    app.window.mockRpc = (method, params) => method === 'get_pairing' ? failure() : rpc(method, params);
    await click(app, 'reload');
    assert.match(get('#content').innerHTML, /刷新配对码/);
    assert.doesNotMatch(get('#content').innerHTML, /配对二维码|copyLink/);
    app.window.mockRpc = rpc;
    await click(app, 'reload');
    assert.match(get('#content').innerHTML, /配对二维码/);
  }
});

test('the desktop preview uses its injected QR and link once', async () => {
  const {rpc} = await preview();
  const valid = await rpc('get_pairing');
  const native = await preview('pairing', {previewPairing: valid});
  assert.ok(native.get('#content').innerHTML.includes(encodeURIComponent(valid.candidates[0].svg)));
  native.get('#address').value = '0';
  await click(native.app, 'copyLink');
  assert.equal(native.sent('copy_to_clipboard')[0].text, valid.candidates[0].uri);
  await click(native.app, 'reload');
  await click(native.app, 'copyLink');
  assert.notEqual(native.sent('copy_to_clipboard')[1].text, valid.candidates[0].uri);
});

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
