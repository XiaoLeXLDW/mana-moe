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
      dataset: {}, children: [], focus() {}, setAttribute() {},
      addEventListener(type, listener) { this['on' + type] = listener; },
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

function editField(get, key, field) {
  return get('#content').oninput({target: {dataset: {key}, closest() {}, ...field}});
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

test('Radar shows both services, per-source health and the public request destinations', async () => {
  const {app, get, rpc} = await preview('rules');
  const html = get('#content').innerHTML;
  assert.match(html, /重置雷达/);
  assert.match(html, /id="radar-live-summary"/);
  assert.match(html, /全部正常/);
  assert.match(html, /23\/23 来源正常/);
  assert.match(html, /Codex · 正常/);
  assert.match(html, /Gemini · AGY · 正常/);
  const details = html.match(/<details[^>]*>([\s\S]*?)<\/details>/)[1];
  assert.match(details, /OpenAI 状态概览[\s\S]*?status\.openai\.com[\s\S]*?>官方<[\s\S]*?>OK</);
  assert.match(details, /Gemini Radar 台账[\s\S]*?geminiradar\.com[\s\S]*?>社区<[\s\S]*?>OK</);
  const rust = readFileSync(join(__dirname, '../../mana-core/src/radar/sources.rs'), 'utf8');
  const privacy = readFileSync(join(__dirname, '../../../../docs/PRIVACY.md'), 'utf8');
  const {radar} = await rpc('get_overview');
  const endpoints = {};
  for (const [, fields] of rust.matchAll(/Source \{([^{}]+)\}/g)) {
    const source = Object.fromEntries([...fields.matchAll(/(\w+):\s*"([^"]+)"/g)].map(([, key, value]) => [key, value]));
    if (!source.id) continue;
    const {id, url, ...metadata} = source;
    endpoints[id] = url;
    for (const [key, value] of Object.entries(metadata)) assert.equal(radar.source_meta[id][key], value, id + '.' + key);
    assert.ok(privacy.includes('| `' + id + '` | ' + source.name + ' | `' + url + '` |'), id);
    assert.ok(details.includes(url.replaceAll('&', '&amp;')), url);
  }
  assert.equal(Object.keys(endpoints).length, 23);
  assert.equal(new Set(Object.values(endpoints).map(url => new URL(url).host)).size, 16);
  assert.deepEqual(structuredClone(runInContext('radarEndpoints', app)), endpoints);
  assert.deepEqual(Object.keys(radar.source_meta).sort(), Object.keys(endpoints).sort());
  for (const disclosure of [details, privacy]) {
    assert.ok(disclosure.includes('https://publish.x.com/oembed'));
    assert.ok(disclosure.includes('omit_script=true'));
  }
});

test('Radar distinguishes healthy collection from an official service outage', async () => {
  const {app, get, rpc} = await preview('rules');
  const next = await rpc('get_overview');
  next.radar.service_status.codex = {status: 'outage', label: 'OpenAI Codex 官方状态中断', active_incidents: 2};
  next.radar.service_status.antigravity = {status: 'unknown', label: 'Google 官方状态未知'};
  app.window.mockRpc = async () => next;
  await app.poll();
  const html = get('#radar-live-summary').innerHTML;
  assert.match(html, /雷达采集[\s\S]*全部正常[\s\S]*23\/23 来源正常/);
  assert.match(html, /官方服务[\s\S]*Codex · 中断 \(2\)[\s\S]*Gemini · AGY · 未知/);
});

test('Radar polling updates only the live summary and preserves unsaved rule inputs', async () => {
  const {app, get, sent, rpc} = await preview('rules');
  const content = get('#content');
  const live = get('#radar-live-summary');
  get('#radar-live-summary details').open = true;
  await editField(get, 'rules.quota_drop_step_percent', {type: 'number', valueAsNumber: 7});
  await editField(get, 'rules.quiet_hours.start', {type: 'time', value: '02:15'});
  let writes = 0;
  Object.defineProperty(content, 'innerHTML', {set() { writes++; }});

  const next = await rpc('get_overview');
  next.radar.status = 'partial_failure';
  next.radar.source_meta.home.status = 'error';
  next.radar.service_status.antigravity.status = 'degraded';
  const original = app.window.mockRpc;
  app.window.mockRpc = async (method, params) => method === 'get_overview' ? next : original(method, params);
  await app.poll();
  assert.match(live.innerHTML, /部分来源异常/);
  assert.match(live.innerHTML, /22\/23 来源正常/);
  assert.match(live.innerHTML, /<details open>/);
  assert.match(live.innerHTML, /Codex Radar[\s\S]*?>异常</);
  assert.match(live.innerHTML, /Gemini · AGY · 性能下降/);
  assert.equal(writes, 0);
  assert.equal(get('#unsaved').textContent, '有未保存的更改');
  assert.deepEqual(sent('save_config'), []);
  await click(app, 'save');
  assert.deepEqual(sent('save_config'), [{rules: {quota_drop_step_percent: 7, quiet_hours: {start: '02:15'}}}]);
});

test('Radar treats source names, domains and official service text as plain text', async () => {
  const {app, get, rpc} = await preview('rules');
  const next = await rpc('get_overview');
  next.radar.source_meta = {
    home: {name: '<script>alert("x")</script>', domain: "a&b'<img src=x onerror=alert(1)>", tier: 'official', status: 'ok'},
    '<svg onload=alert(1)>': {tier: '"><iframe>', status: '"><script>'},
  };
  next.radar.service_status = {
    codex: {label: '"><img src=x onerror=alert(2)>', scope: "'&<script>", status: 'operational'},
    antigravity: {status: '"><svg onload=alert(3)>'},
  };
  app.window.mockRpc = async () => next;
  await app.refresh();
  const html = get('#radar-live-summary').innerHTML;
  assert.match(html, /&lt;script&gt;alert\(&quot;x&quot;\)&lt;\/script&gt;/);
  assert.match(html, /a&amp;b&#39;&lt;img src=x onerror=alert\(1\)&gt;/);
  assert.match(html, /&lt;svg onload=alert\(1\)&gt;/);
  assert.match(html, /&quot;&gt;&lt;img src=x onerror=alert\(2\)&gt;/);
  assert.match(html, /&#39;&amp;&lt;script&gt;/);
  assert.doesNotMatch(html, /<(?:script|img|svg|iframe)\b|\s(?:onerror|onload)=["']/i);
});

test('Radar collection and alerts save independent patches in both directions', async () => {
  const {app, get, rpc, sent} = await preview('rules');
  const toggle = async (key, checked) => {
    assert.ok(get('#content').innerHTML.includes('data-key="' + key + '"'));
    await editField(get, key, {type: 'checkbox', checked});
    await click(app, 'save');
  };
  await toggle('rules.radar_notifications_enabled', false);
  assert.equal((await rpc('get_overview')).radar.status, 'ok');
  await toggle('radar.enabled', false);
  assert.match(get('#radar-live-summary').innerHTML, /已关闭/);
  assert.match(get('#radar-live-summary').innerHTML, /未开启/);
  assert.doesNotMatch(get('#radar-live-summary').innerHTML, /来源正常/);
  const disabled = (await rpc('get_overview')).radar;
  for (const provider of ['codex', 'antigravity']) {
    assert.equal(disabled.service_status[provider].status, 'unknown');
    assert.equal(disabled.service_status[provider].observed_at, null);
  }
  await toggle('rules.radar_notifications_enabled', true);
  assert.equal((await rpc('get_overview')).radar.status, 'disabled');
  await toggle('radar.enabled', true);
  assert.match(get('#radar-live-summary').innerHTML, /全部正常/);
  assert.deepEqual(sent('save_config'), [
    {rules: {radar_notifications_enabled: false}}, {radar: {enabled: false}},
    {rules: {radar_notifications_enabled: true}}, {radar: {enabled: true}},
  ]);
});

test('Radar preview keeps the three legacy keys and attributes the new data to registered sources', async () => {
  const {rpc} = await preview('rules');
  const {radar} = await rpc('get_overview');
  assert.deepEqual(Object.keys(radar.sources).sort(), ['home', 'ratings', 'speed']);
  for (const key of ['tracks', 'incidents', 'reset_ledger', 'news', 'ratings', 'speed']) {
    assert.ok(radar[key]?.length, key);
    for (const item of radar[key]) {
      assert.ok(['codex', 'antigravity'].includes(item.provider));
      if (item.source === 'openai_status') assert.equal(item.source_name, 'OpenAI 官方状态');
      else if (key !== 'tracks') assert.equal(item.source_name, radar.source_meta[item.source].name);
      for (const source of item.reported_by ?? []) assert.ok(radar.source_meta[source], source);
    }
  }
  assert.deepEqual([...radar.incidents[0].reported_by], ['openai_incidents', 'openai_atom']);
  assert.equal(radar.incidents[0].kind, 'incident');
  assert.ok(Number.isInteger(radar.incidents[0].updated_at_epoch));
  const home = radar.reset_ledger.find(item => item.source === 'home');
  assert.equal(home.ledger_kind, 'direct');
  assert.equal(home.confirmation, 'owner');
  for (const item of [...radar.reset_ledger, ...radar.news]) assert.equal(item.url, item.evidence_urls[0]);
  assert.ok(radar.reset_ledger.some(item => item.verification === 'corroborated' && item.independent_evidence_count >= 2));
  assert.ok(radar.ratings.some(item => item.metric === 'benchmark_iq'));
  assert.ok(radar.speed.some(item => item.source === 'tokrate_speed' && item.window === '24h'));
});

test('Radar distinguishes the first sync from a failed poll on a legacy v1 snapshot', async () => {
  const {app, get, rpc} = await preview('rules');
  const next = await rpc('get_overview');
  const sources = {home: {status: 'unavailable'}, ratings: {status: 'unavailable'}, speed: {status: 'unavailable'}};
  next.radar = {status: 'unavailable', sources};
  app.window.mockRpc = async () => structuredClone(next);
  await app.refresh();
  const live = get('#radar-live-summary');
  assert.match(live.innerHTML, /等待首轮同步/);
  assert.equal(live.innerHTML.match(/>待采集</g).length, 3);
  assert.doesNotMatch(live.innerHTML, /未开启/);
  assert.doesNotMatch(live.innerHTML, /Codex · 正常|Gemini · AGY · 正常|部分来源异常/);
  next.radar.status = 'partial_failure';
  for (const source of Object.values(sources)) source.status = 'error';
  await app.refresh();
  assert.match(live.innerHTML, /部分来源异常/);
  assert.match(live.innerHTML, /0\/3 来源正常/);
  assert.match(live.innerHTML, /Codex Radar 评分[\s\S]*?codexradar\.com[\s\S]*?>异常</);
  assert.match(live.innerHTML, /Agent Speed[\s\S]*?speed-api\.codexradar\.com[\s\S]*?>异常</);
  sources.home.stale = true;
  await app.refresh();
  assert.match(live.innerHTML, /Codex Radar[\s\S]*?>已过期</);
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
