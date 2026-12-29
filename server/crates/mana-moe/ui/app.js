'use strict';

const query = new URLSearchParams(location.search);
const preview = query.get('mock') === '1';
const $ = selector => document.querySelector(selector);
const all = selector => Array.from(document.querySelectorAll(selector));
const content = $('#content');
const bar = $('#bar');
const pages = {overview: '总览', pairing: '配对手机', server: '服务器', rules: '通知规则', logs: '日志', about: '关于'};
const modes = {off: '关闭', fallback: '断连兜底', always: '始终双发'};
const icons = {
  overview: 'M3 10 12 2l9 8v10q0 1-1 1h-5v-8H9v8H4q-1 0-1-1z',
  pairing: 'M7 2h10q2 0 2 2v16q0 2-2 2H7q-2 0-2-2V4q0-2 2-2M10 5h4M11 19h2',
  server: 'M4 3h16q2 0 2 2v3q0 2-2 2H4q-2 0-2-2V5q0-2 2-2M4 14h16q2 0 2 2v3q0 2-2 2H4q-2 0-2-2v-3q0-2 2-2M6 6.5h1M6 17.5h1',
  rules: 'M10 20q2 3 4 0M12 2a7 7 0 0 0-7 7q0 5-2.5 7v1h19v-1Q19 14 19 9a7 7 0 0 0-7-7',
  logs: 'M5 2h9l5 5v15H5zM14 2v6h5M8.5 12h7m-7 4h7',
  about: 'M12 22a10 10 0 1 0 0-20 10 10 0 1 0 0 20M12 11v6M12 7v.5',
  copy: 'M9 8h11v13H9zM5 16H3V3h11v2',
  monitor: 'M2 4h20v13H2zM12 17v4m-4 0h8',
  cloud: 'M7 19a5 5 0 0 1-1-10 7 7 0 0 1 13 2 4 4 0 0 1-1 8z',
  refresh: 'M21 4v6h-6M3 20v-6h6M21 10A9.2 9.2 0 0 0 4 7m-1 7a9.2 9.2 0 0 0 17 3',
  list: 'M3 5h1m4 0h13M3 12h1m4 0h13M3 19h1m4 0h13',
  ring: 'M12 3a9 9 0 1 1-6.4 2.6L12 12zM12 8V3',
  eye: 'M2 12Q12-4 22 12 12 28 2 12M15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0',
  hide: 'M3 3l18 18M9 5q7-2 13 7l-2 3M5 8l-3 4q6 9 14 6',
  key: 'M13 11a6 6 0 1 0-2-2L2 18v4h4v-3h3v-3zM17 6h.5',
  tools: 'M21 4a6 6 0 0 1-7 8L6 21a2.5 2.5 0 0 1-3-4l9-8a6 6 0 0 1 7-7l-4 4 2 2z',
  send: 'M2 10 22 2l-8 20-3-9zM11 13 22 2',
  radar: 'M12 12 21 3M21.5 9a10 10 0 1 1-6.5-6.5M17.8 11a6 6 0 1 1-5-5M12 12h.2',
  moon: 'M21 14a9.5 9.5 0 0 1-11-11 9.5 9.5 0 1 0 11 11',
  drop: 'M2 6l8 8 4-4 8 8m0-7v7h-7',
  clear: 'M6 6l12 12M6 18 18 6',
  mute: 'M4 4l16 16M9 4a7 7 0 0 1 10 6l.3 3M5 8q0 6-2 9h13M10 20q2 3 4 0',
  folder: 'M2 5h7l2 2h11v13H2zM2 10h20',
  link: 'M14 3h7v7M21 3 10 14M9 5H3v16h16v-6',
};
function icon(name) {
  return `<svg class="icon" aria-hidden="true" viewBox="0 0 24 24"><path d="${icons[name]}"/></svg>`;
}
function esc(value) {
  return String(value ?? '').replace(/[&<>"']/g, ch => ({'&':'&amp;', '<':'&lt;', '>':'&gt;', '"':'&quot;', "'":'&#39;'}[ch]));
}
function action(id, text, symbol, cls = '') {
  return `<button type="button" class="${cls}" data-action="${id}">${symbol ? icon(symbol) : ''}${text}</button>`;
}
function glyph(id, label, symbol) {
  return `<button type="button" class="square" title="${label}" aria-label="${label}" data-action="${id}">${icon(symbol)}</button>`;
}
function header(title, actions = '') {
  return `<div class="row heading"><h1>${title}</h1>${actions}</div>`;
}
function panel(symbol, title, body, extra = '') {
  return `<article class="glass"><div class="row"><h2>${icon(symbol)}${title}</h2>${extra}</div>${body}</article>`;
}
function chip(text, color = '') {
  return `<span class="chip ${color}">${esc(text)}</span>`;
}

const pending = new Map();
let sequence = 0;
function post(message) {
  window.ipc?.postMessage(JSON.stringify(message));
}
function rpc(method, params = {}) {
  if (preview) return window.mockRpc(method, params);
  return new Promise((resolve, reject) => {
    const id = ++sequence;
    const timer = setTimeout(() => {
      pending.delete(id);
      reject(new Error('请求超时，请重试'));
    }, method === 'browse_file' || method === 'agy_hook' ? 300000 : 30000);
    pending.set(id, {resolve, reject, timer});
    post({id, method, params});
  });
}
window.receive = ({id, result, error}) => {
  const request = pending.get(id);
  if (!request) return;
  pending.delete(id);
  clearTimeout(request.timer);
  if (error) request.reject(new Error(error.message || error));
  else request.resolve(result);
};
const systemTheme = matchMedia('(prefers-color-scheme: dark)');
function applyTheme() {
  const theme = query.get('theme');
  const dark = preview && ['dark','light'].includes(theme) ? theme === 'dark' : systemTheme.matches;
  document.documentElement.dataset.theme = dark ? 'dark' : 'light';
  post({method: 'theme', params: {dark}});
}
systemTheme.addEventListener('change', applyTheme);
applyTheme();

let page, info, snapshot, config, draft, pairingInfo, hook, autostart;
let busy = false, disconnected = false, autoScroll = true, lines = [];
let refreshSequence = 0;
let hostVisible = true;
let rings = query.get('view') === 'ring';
try { if (!query.has('view') && (!preview || location.protocol === 'file:')) rings = localStorage.getItem('view') === 'ring'; } catch {}
let toastTimer;
function toast(text, long = false) {
  const box = $('#toast');
  clearTimeout(toastTimer);
  box.textContent = text;
  box.hidden = false;
  toastTimer = setTimeout(() => box.hidden = true, long ? 5200 : 2400);
}
function fail(error) {
  toast(error.message || error, true);
}
function ask(title, detail, accept, requireRelayToken = false) {
  const dialog = $('dialog');
  if (dialog.open || dialog.onclose) return false;
  const token = $('#current-relay-token');
  token.hidden = !requireRelayToken;
  token.value = '';
  $('#question').textContent = title;
  $('#detail').textContent = detail;
  $('#accept').textContent = accept;
  $('#accept').onclick = () => {
    if (!requireRelayToken || token.reportValidity()) dialog.close('ok');
  };
  $('#cancel').onclick = () => dialog.close('cancel');
  dialog.returnValue = '';
  dialog.showModal();
  if (requireRelayToken) token.focus();
  return new Promise(resolve => dialog.onclose = () => {
    resolve(dialog.returnValue === 'ok' && (requireRelayToken ? token.value : true));
    dialog.onclose = null;
    token.value = '';
    token.hidden = true;
  });
}
async function copy(text) {
  await rpc('copy_to_clipboard', {text});
  toast('已复制到剪贴板');
}

const pad = n => String(n).padStart(2, '0');
const now = () => Math.floor(Date.now() / 1000);
function age(t) {
  if (!t) return '暂无采样';
  const s = Math.max(0, now() - t);
  if (s < 60) return s + ' 秒前';
  if (s < 3600) return Math.floor(s / 60) + ' 分钟前';
  return Math.floor(s / 3600) + ' 小时前';
}
function countdown(t) {
  if (!t) return '等待重置时间';
  const s = t - now();
  if (s <= 0) return '等待新采样';
  const d = Math.floor(s / 86400);
  return '倒计时 ' + (d ? d + ' 天 ' : '') + [Math.floor(s / 3600) % 24, Math.floor(s / 60) % 60, s % 60].map(pad).join(':');
}
function resetTime(t) {
  const date = new Date(t * 1000);
  if (!t || !Number.isFinite(+date)) return '重置时间未知';
  return '重置 ' + pad(date.getMonth() + 1) + '-' + pad(date.getDate()) + ' ' + date.toTimeString().slice(0, 8);
}
function relayStatus() {
  const relay = snapshot.relay;
  if (!relay.enabled) return chip('未启用');
  if (relay.error) return chip('错误 · ' + relay.error, 'red');
  if (!relay.last_sync_at) return chip('连接中', 'amber');
  return chip('已连接 · ' + age(relay.last_sync_at) + '同步', 'green');
}
function tick() {
  if (!hostVisible || document.hidden || !snapshot) return;
  if (page === 'pairing') return expirePairing();
  if ($('#relay')) $('#relay').innerHTML = relayStatus();
  if (page !== 'overview') return;
  all('[data-reset]').forEach(el => el.textContent = countdown(+el.dataset.reset));
  const {daemon, relay} = snapshot;
  const parts = [
    'Codex ' + age(daemon.last_codex_sample_at), 'agy ' + age(daemon.last_antigravity_sample_at),
    '云中继 ' + (!relay.enabled ? '未启用' : relay.error ? '错误' : relay.last_sync_at ? '在线' : '连接中'),
    relay.enabled && relay.fcm_devices != null && 'FCM ' + relay.fcm_devices + ' 台设备',
    'ntfy ' + modes[daemon.ntfy_mode],
  ];
  bar.innerHTML = parts.filter(Boolean).map(text => '<span>' + esc(text) + '</span>').join('');
}
function tone(q) {
  if (!q) return 'cyan';
  const threshold = snapshot.rules.low_quota_threshold_percent;
  if (q.remaining_percent <= Math.min(10, threshold)) return 'red';
  if (q.remaining_percent <= threshold) return 'amber';
  if (q.provider === 'codex') return 'green';
  return /gemini/i.test(q.group) ? 'cyan' : 'gold';
}
function quotaCard(q) {
  const value = Math.min(100, Math.max(0, +q.remaining_percent));
  const name = `<b title="${esc(q.label)}">${esc(q.label)}</b>`;
  const times = `<div class="times"><span data-reset="${Number(q.resets_at)}"></span><span>${resetTime(q.resets_at)}</span></div>`;
  const meter = rings
    ? `<div class="dial"><svg viewBox="0 0 110 110"><circle cx="55" cy="55" r="49"/><circle cx="55" cy="55" r="49" pathLength="100" stroke-dasharray="${value} 100"/></svg><strong>${value}%</strong></div>`
    : `<progress max="100" value="${value}"></progress>`;
  const source = q.stale ? '采样已过期' : q.provider === 'codex' ? 'Codex 实时' : 'agy 同步';
  return `<article class="glass quota ${tone(q)}">
    <div class="row"><i></i>${name}${!rings || q.stale ? '<small>' + source + '</small>' : ''}
    ${rings ? '' : '<strong>' + value + '%</strong>'}</div>${meter}${times}</article>`;
}
function overview() {
  const {quotas, credits} = snapshot;
  const active = quotas.filter(q => !q.stale && Number.isFinite(q.remaining_percent));
  const lowest = active.slice().sort((a, b) => a.remaining_percent - b.remaining_percent)[0];
  return `<div class="hero glass ${tone(lowest)}">
      <div class="hero-value"><h2>当前最低蓝条</h2>
      <strong>${lowest ? lowest.remaining_percent + '%' : '—'}</strong>
      <span>${esc(lowest?.label || '等待有效采样')}</span></div>
      <div class="metrics">${chip('重置券 ' + (credits.codex_reset_credits.available_count ?? '—') + ' 张', 'gold')}
      ${chip('AI Credits ' + (credits.antigravity_ai_credits.remaining_amount ?? '—'), 'cyan')}
      ${chip('活跃池 ' + active.length + ' 个', 'green')}</div>
    </div>
    <div class="quotas ${rings ? 'rings' : ''}">${quotas.map(quotaCard).join('') ||
      `<div class="empty"><h2>${snapshot.paths.codex ? '正在等待首次采样' : '未找到 Codex'}</h2>
        ${action('server', '检查程序路径', 'tools')}</div>`}</div>`;
}
function renderOverview() {
  const body = $('#overview');
  if (!body) return;
  body.innerHTML = overview();
  for (const key of ['list', 'ring']) {
    $(`[data-action="${key}"]`).setAttribute('aria-pressed', String((key === 'ring') === rings));
  }
  tick();
}

function pairingHeader(extra = '') {
  return header(pages.pairing, extra + action('reload', '刷新配对码', 'refresh'));
}
function clearPairing(message) {
  pairingInfo = null;
  content.innerHTML = pairingHeader() + `<div class="empty" role="status">${esc(message)}</div>`;
}
function expirePairing() {
  if (pairingInfo && pairingInfo.expires_at <= now()) clearPairing('配对码已过期，请刷新配对码。');
}
async function loadPairing() {
  const selected = pairingInfo?.candidates[$('#address')?.value]?.lan;
  clearPairing('正在生成配对码…');
  try {
    const result = await rpc('get_pairing');
    if (!Number.isSafeInteger(result?.expires_at) || result.ttl_seconds !== 300 || !Array.isArray(result.candidates)) {
      throw new Error('配对信息无效');
    }
    for (const item of result.candidates) {
      const params = new URL(item.uri).searchParams;
      if (!item.svg || !item.lan || !item.uri.startsWith('manamoe://pair?') ||
          params.get('v') !== '2' || params.has('token') || params.get('lan') !== item.lan ||
          !/^[\w-]{43}$/.test(params.get('code')) || params.get('exp') !== String(result.expires_at)) {
        throw new Error('配对链接无效');
      }
    }
    pairingInfo = result;
    renderPairing(Math.max(0, result.candidates.findIndex(item => item.lan === selected)));
  } catch (error) {
    clearPairing('无法生成配对码，请重试。');
    fail(error);
  }
}
function renderPairing(index = 0) {
  expirePairing();
  if (!pairingInfo) return;
  const {candidates: addresses, expires_at} = pairingInfo;
  const item = addresses[index];
  if (!item) {
    content.innerHTML = pairingHeader() + `<div class="empty">暂时没有可配对的地址${action('server','检查访问范围')}</div>`;
    return;
  }
  const title = pairingHeader(chip(new Date(expires_at * 1000).toTimeString().slice(0, 8) + ' 到期', 'amber'));
  const local = item.label === '仅本机' || config.server.host === '127.0.0.1';
  const options = addresses.map(({lan, label}, i) =>
    `<option value="${i}" ${i === index ? 'selected' : ''}>${esc(lan.replace(/^https?:\/\//, ''))} · ${esc(label)}${i || local ? '' : '（推荐）'}</option>`);
  content.innerHTML = title + `<div class="pair">
    <article class="glass">
      <h2>${icon('monitor')}${esc(item.name)}<i></i></h2>
      <div class="qr"><img alt="配对二维码" src="data:image/svg+xml,${encodeURIComponent(item.svg)}"></div>
      <div class="address"><select aria-label="配对地址" id="address">${options.join('')}</select></div>
      <div class="row">${action('copyLink', '复制配对链接', 'copy', 'primary')}
      ${local ? action('server', '设置访问范围') : addresses.length > 1 ? action('next', '换一个地址', 'refresh') : ''}</div>
      <p>${local ? '仅本机地址无法直连手机，请开启局域网访问。' : '手机与电脑连接同一网络后，用 App 扫码配对。'}</p>
      ${$('#pairing-notice').innerHTML}
    </article>
  </div>`;
}

function read(obj, field) {
  return field.split('.').reduce((value, key) => value[key], obj);
}
function update(field, value) {
  const keys = field.split('.');
  const key = keys.pop();
  read(draft, keys.join('.'))[key] = value;
  dirtyState();
}
// Only send changed fields, so changes from phone-side settings are preserved.
function patch() {
  const changes = {};
  for (const section of page === 'rules' ? ['rules','radar'] : ['server','relay','ntfy','codex','antigravity']) {
    for (const [field, value] of Object.entries(draft[section])) {
      const before = config[section][field];
      if (JSON.stringify(value) !== JSON.stringify(before)) {
        (changes[section] ??= {})[field] = field === 'quiet_hours'
          ? Object.fromEntries(Object.entries(value).filter(([key, v]) => v !== before[key]))
          : value;
      }
    }
  }
  return changes;
}
function dirty() {
  return draft && !!Object.keys(patch()).length;
}
function dirtyState() {
  if (!draft) return;
  const changed = dirty();
  $('#unsaved').textContent = changed ? '有未保存的更改' : '';
  for (const button of all('#bar button')) button.disabled = !changed || busy;
}
function fieldBox(field, name, controls) {
  return `<div class="field" data-field="${field}"><span>${name}</span>
    <div class="controls">${controls}</div><small class="error" role="alert"></small></div>`;
}
function input(field, name, type = 'text', placeholder = '') {
  return fieldBox(field, name, `<input type="${type}" aria-label="${name}" data-key="${field}"
    placeholder="${placeholder}" value="${esc(read(draft, field))}" autocomplete="off" spellcheck="false">`);
}
function secret(field, name, hint = '') {
  const value = read(draft, field);
  const editable = field !== 'server.token';
  return fieldBox(field, name, `<div class="secret">
    <input type="password" aria-label="${name}" data-key="${field}" autocomplete="off" spellcheck="false"
      placeholder="${value ? '••••••••' : hint}" ${editable ? '' : 'readonly'}>
    ${glyph('reveal', '显示或隐藏' + name, 'eye')}</div>${glyph('copySecret', '复制' + name, 'copy')}
    ${field === 'relay.token' ? glyph('genRelayToken', '生成随机中继令牌', 'key') : ''}
    ${editable && (value || field === 'relay.token') ? glyph('clear', '清空' + name, 'clear') : ''}`);
}
function segment(field, name, options) {
  return fieldBox(field, name, `<div class="segment" role="group" aria-label="${name}">${Object.entries(options).map(([val, text]) =>
    `<button type="button" data-option="${val}" aria-pressed="${val === read(draft, field)}">${text}</button>`).join('')}</div>`);
}
function toggle(name, key, checked = read(draft, key)) {
  return `<label class="switch">${name}<input type="checkbox" role="switch" data-key="${key}" ${checked ? 'checked' : ''}></label>`;
}
function pathField(section) {
  const field = section + '.executable';
  const name = section === 'codex' ? 'Codex' : 'agy';
  const path = read(draft, field);
  const custom = path && path !== 'codex' && path !== 'agy';
  return fieldBox(field, name, `
    <span class="path" title="${esc(path)}">${custom ? chip('自定义','cyan') : snapshot.paths[section] ? chip('自动检测 ✓','green') : chip('未找到','red')}</span>
    ${action('browse', '浏览…')}${custom ? action('auto', '恢复自动') : ''}`) +
    (custom ? `<small class="filepath">${esc(path)}</small>` : '');
}
function server() {
  return panel('monitor', '本机监听', `<div class="grid">
    ${input('server.port','端口','number')}${segment('server.host','访问范围', {'127.0.0.1':'仅本机', '0.0.0.0':'局域网'})}
    ${secret('server.token', '访问令牌')}
    <div class="row">${action('regenerate','重新生成','key')}<small>更换令牌后手机需重新配对</small></div>
    </div>`) +
    panel('cloud','云中继', `<div class="grid">
      ${input('relay.url','地址','url','https://relay.example.com')}${secret('relay.token','令牌','留空使用访问令牌')}
      ${input('relay.interval_seconds','间隔（秒）','number')}
      <div class="row">${action('syncRelay','同步令牌到中继','key')}<small>留空使用本机访问令牌</small></div>
    </div>`, `${toggle('启用','relay.enabled')}<div id="relay">${relayStatus()}</div>`) +
    panel('send','ntfy 推送', `<div class="grid">
      ${input('ntfy.server_url','服务器','url')}${secret('ntfy.topic','主题','填写 Topic')}
      ${secret('ntfy.token','令牌','可选')}${segment('ntfy.mode','模式', modes)}
      ${input('ntfy.fallback_timeout_seconds','超时（秒）','number')}<small>断连兜底模式下，超过此时间后改用 ntfy 推送。</small>
    </div>`, action('test','发送测试','send')) +
    panel('tools','程序路径', `<div class="grid"><div>${pathField('codex')}</div><div>${pathField('antigravity')}</div></div>`);
}
function excludedWindows(ids = draft.rules.excluded_windows) {
  // The rule engine accepts both the full quota ID and its legacy form without "codex:".
  const known = new Set([...ids, ...snapshot.quotas.map(q => q.id)]);
  return [...new Set(ids.map(id => known.has('codex:' + id) ? 'codex:' + id : id))];
}
function exclusions() {
  const excluded = excludedWindows();
  const label = id => snapshot.quotas.find(q => q.id === id)?.label || id;
  const choices = snapshot.quotas.filter(q => !excluded.includes(q.id));
  return `<div class="row wrap" id="exclusions">
    ${excluded.map((id,i) => `<button type="button" title="${esc(id)}" data-remove="${i}">${esc(label(id))} ×</button>`).join('')}
    <select aria-label="排除额度窗口" id="exclude" ${choices.length ? '' : 'disabled'}>
      <option value="">${choices.length ? '＋ 添加窗口' : '暂无可选窗口'}</option>
      ${choices.map(q => `<option value="${esc(q.id)}">${esc(q.label)} · ${esc(q.id)}</option>`).join('')}
    </select></div>`;
}
// Display only. The Rust collector owns all requests.
const radarEndpoints = {
  home: 'https://codexradar.com/',
  ratings: 'https://codexradar.com/api/model-ratings?history=14',
  speed: 'https://speed-api.codexradar.com/api/agent-speed/public/models?source=all&window=5m',
  geminiradar_ledger: 'https://geminiradar.com/reset-forecast/ledger.json',
  geminiradar_home: 'https://geminiradar.com/',
  geminiradar_iq: 'https://geminiradar.com/model-iq-data.json',
  nextreset_codex: 'https://nextreset.org/api/v1/events.json',
  nextreset_gemini: 'https://nextreset.net/api/gemini',
  codex_reset: 'https://codex-reset.com/api/timeline',
  reset_tracker: 'https://reset-tracker.com/api/v1/resets.json',
  didcodexreset: 'https://didcodexreset.com/openapi/v1/records?lang=zh-CN',
  agyreset: 'https://agyreset.com/openapi/v1/records?lang=zh-CN',
  resetbell_codex: 'https://resetbell.dev/api/v1/updates/changes?provider=codex&limit=30',
  resetbell_gemini: 'https://resetbell.dev/api/v1/updates/changes?provider=gemini&limit=20',
  antigravity_resets: 'https://antigravity-resets.com/api/v1/resets',
  openai_summary: 'https://status.openai.com/api/v2/summary.json',
  openai_incidents: 'https://status.openai.com/api/v2/incidents.json',
  openai_atom: 'https://status.openai.com/feed.atom',
  google_cloud_incidents: 'https://status.cloud.google.com/incidents.json',
  google_workspace_incidents: 'https://www.google.com/appsstatus/dashboard/incidents.json',
  antigravity_releases: 'https://antigravity.google/assets/data/releases-live.json',
  antigravity_blog: 'https://antigravity.google/blog/rss.xml',
  tokrate_speed: 'https://tokrate.dev/api/public/v1/board?window=24h',
};
function radarSummary(radar, expanded = false) {
  const state = radar?.status ?? (config.radar.enabled ? 'unavailable' : 'disabled');
  const overall = state === 'disabled' ? chip('已关闭') : state === 'ok' ? chip('全部正常','green')
    : state === 'partial_failure' ? chip('部分来源异常','amber') : chip('等待首轮同步','cyan');
  const sources = Object.entries(radar?.source_meta ?? {}).filter(([, source]) =>
    source && typeof source === 'object' && !Array.isArray(source));
  if (!sources.length && radar?.sources) {
    const legacy = {home: 'Codex Radar', ratings: 'Codex Radar 评分', speed: 'Agent Speed (速蹬)'};
    for (const [id, name] of Object.entries(legacy)) {
      const domain = id === 'speed' ? 'speed-api.codexradar.com' : 'codexradar.com';
      if (radar.sources[id]) sources.push([id, {...radar.sources[id], name, domain, tier: 'community'}]);
    }
  }
  const healthy = sources.filter(([, source]) => source.status === 'ok' && !source.stale).length;
  function service(key, name) {
    const item = radar?.service_status?.[key];
    if (!item || state === 'disabled') return '';
    const [label, color] = item.status === 'operational' ? ['正常','green'] : item.status === 'degraded' ? ['性能下降','amber']
      : item.status === 'outage' ? ['中断','red'] : ['未知',''];
    const detail = [item.label, item.scope].filter(Boolean).join(' · ');
    const count = Number.isInteger(item.active_incidents) && item.active_incidents > 0 ? ' (' + item.active_incidents + ')' : '';
    return `<span title="${esc(detail)}">${chip(name + ' · ' + label + count, color)}</span>`;
  }
  const services = service('codex','Codex') + service('antigravity','Gemini · AGY');
  const rows = sources.map(([id, source]) => {
    const tier = source.tier === 'official' ? chip('官方','cyan') : chip('社区');
    const health = source.stale ? chip('已过期','amber') : source.status === 'ok' ? chip('OK','green')
      : source.status === 'unavailable' ? chip('待采集','cyan') : source.status === 'disabled' ? chip('未开启') : chip('异常','amber');
    const url = Object.hasOwn(radarEndpoints, id) ? radarEndpoints[id] : source.domain;
    return `<div class="radar-source"><span>${esc(source.name || id)}</span><small title="${esc(source.domain)}">${esc(url)}</small>${tier}${health}</div>`;
  }).join('');
  return `<div class="row wrap" role="status"><small>雷达采集</small>${overall}
    ${sources.length && state !== 'disabled' ? `<small>${healthy}/${sources.length} 来源正常</small>` : ''}
    ${services ? '<small>官方服务</small>' + services : ''}</div>
    <details${expanded ? ' open' : ''}><summary>来源明细与访问范围</summary>
      <p>下表列出官方状态、发布动态和社区数据的固定请求地址。仅在核验白名单中官方账号的公开原帖时，另向 https://publish.x.com/oembed 提交公开帖子链接和 omit_script=true。</p>
      ${rows}</details>`;
}
function rules() {
  return panel('drop','额度下降提醒', `<div class="thresholds">
    ${input('rules.quota_drop_step_percent','常规步长（%）','number')}
    ${input('rules.low_quota_threshold_percent','低额度阈值（%）','number')}
    ${input('rules.low_quota_drop_step_percent','低额度步长（%）','number')}
    ${input('rules.short_window_drop_step_percent','短窗口步长（%）','number')}
    ${input('rules.short_window_low_drop_step_percent','短窗口低额步长（%）','number')}
    <small>短窗口指时长不超过 24 小时的额度池。</small></div>`) +
    panel('rules','重置与到期', `<div class="switches">
      ${toggle('额度重置','rules.reset_notifications_enabled')}
      ${toggle('重置时间变化','rules.reset_time_notifications_enabled')}
      ${toggle('重置券到期','rules.credit_expiry_notifications_enabled')}</div>`) +
    panel('radar','重置雷达', `<p>默认关闭。开启后定时读取 Codex 和 Antigravity / Gemini 的官方动态与多家社区的公开数据，不发送个人额度、账号、Cookie 或令牌。只关「雷达提醒」仍会刷新，关闭「启用雷达」并保存后停止所有雷达外部请求。</p>
      <div id="radar-live-summary">${radarSummary(snapshot.radar)}</div>`,
      toggle('启用雷达','radar.enabled') + toggle('雷达提醒','rules.radar_notifications_enabled')) +
    panel('mute','不提醒的窗口', exclusions()) +
    panel('moon','免打扰', `<div class="grid quiet">${input('rules.quiet_hours.start','开始时间','time')}
      ${input('rules.quiet_hours.end','结束时间','time')}</div>`, toggle('启用','rules.quiet_hours.enabled'));
}
function settings(unsaved = {}) {
  draft = structuredClone(config);
  for (const [section, fields] of Object.entries(unsaved)) Object.assign(draft[section], fields);
  content.innerHTML = header(page === 'server' ? '服务器设置' : '通知规则') +
    `<div class="settings">${page === 'server' ? server() : rules()}</div>`;
  bar.hidden = false;
  bar.innerHTML = action('save', '保存并应用', '', 'primary') + action('undo','撤销') + '<small id="unsaved"></small>';
  dirtyState();
}
function invalid(key, message) {
  const field = all('[data-field]').find(el => el.dataset.field === key);
  if (!field) throw new Error(message);
  field.querySelector('.error').textContent = message;
  field.querySelector('input,button')?.focus();
  field.scrollIntoView({block: 'nearest'});
  return false;
}
function relayChanged() {
  return draft.relay.url.replace(/\/+$/, '') !== config.relay.url.replace(/\/+$/, '');
}
function validate(section) {
  all('.error').forEach(element => element.textContent = '');
  for (const field of all('input[type=number]')) {
    const key = field.dataset.key;
    if (section && !key.startsWith(section + '.')) continue;
    const [min,max] = key === 'server.port' ? [1024,65535] : key.startsWith('rules.') ? [0,100] : [key.startsWith('relay.') ? 3 : 1,86400];
    const value = field.valueAsNumber;
    if (!(value >= min && value <= max) || (min && !Number.isInteger(value))) {
      return invalid(key, `请输入 ${min} 到 ${max} 之间的${min ? '整数' : '百分比'}`);
    }
  }
  for (const field of all('input[type=time]')) {
    if (!field.value) return invalid(field.dataset.key,'请选择时间');
  }
  if (page === 'rules') return true;
  for (const key of ['relay.url','ntfy.server_url']) {
    if (section && !key.startsWith(section + '.')) continue;
    const url = read(draft,key);
    if (key === 'relay.url' && !section && !url && !draft.relay.enabled) continue;
    try {
      const parsed = new URL(url);
      // URL normalizes other spellings such as 127.1 to loopback. Match the native allowlist literally.
      const local = /^http:\/\/(?:localhost|127\.0\.0\.1|\[::1\])(?::\d*)?(?:\/|$)/i.test(url);
      if (!/^https?:\/\/[^/]/i.test(url) || /[\s\x00-\x1f\x7f\\@?#]/.test(url) || parsed.port === '0' ||
        (parsed.protocol !== 'https:' && !(key === 'relay.url' && local && parsed.protocol === 'http:'))) throw new Error();
    } catch { return invalid(key, key === 'relay.url' ? '请输入 HTTPS 服务地址，本机可用 HTTP' : '请输入 HTTPS 服务地址'); }
  }
  if (section !== 'ntfy' && draft.relay.url && relayChanged() && (config.relay.url || config.relay.token) &&
      (!draft.relay.token || draft.relay.token === '••••••••')) {
    return invalid('relay.token','更换中继地址时，请填写或生成与旧令牌不同的新中继令牌');
  }
  if (section === 'relay') {
    const {token} = draft.relay;
    if (token && token !== '••••••••' && !/^[!-~]{16,256}$/.test(token)) {
      return invalid('relay.token','请输入 16 至 256 个不含空格的可打印 ASCII 字符');
    }
    return true;
  }
  if ((section === 'ntfy' || draft.ntfy.mode !== 'off') && !draft.ntfy.topic) return invalid('ntfy.topic','请先填写主题');
  for (const key of ['relay.token','ntfy.topic','ntfy.token']) {
    if (section && !key.startsWith(section + '.')) continue;
    if (/\s/.test(read(draft,key))) return invalid(key,'不能包含空白字符');
  }
  return true;
}
async function applyChanges(work) {
  busy = true;
  content.inert = true;
  dirtyState();
  try {
    await work();
  } catch (error) {
    const [key, ...reason] = error.message.split(':');
    if (reason.length && all('[data-field]').some(el => el.dataset.field === key)) {
      invalid(key, reason.join(':').trim());
    }
    fail(error);
  } finally {
    busy = false;
    content.inert = false;
    dirtyState();
    openQueuedPage();
  }
}
async function save(testOnly) {
  if (!validate(testOnly ? 'ntfy' : null)) return;
  const changes = patch();
  if (page === 'server') {
    const relay = !testOnly && changes.relay && (changes.relay.url ||
      (draft.relay.enabled && (changes.relay.enabled || changes.relay.token === '')));
    const ntfy = testOnly || changes.ntfy?.server_url || (config.ntfy.mode === 'off' && draft.ntfy.mode !== 'off');
    const destinations = [
      relay && (draft.relay.token ? '中继令牌' : '本机访问令牌') + '将发送到 ' + draft.relay.url,
      ntfy && 'ntfy 主题和已配置的令牌将发送到 ' + draft.ntfy.server_url,
    ].filter(Boolean);
    if (destinations.length && !await ask('确认发送凭据？',
      destinations.join('\n') + '\n请确认地址可信。关闭的服务会在启用或测试时发送。', '继续')) return;
  }
  return applyChanges(async () => {
    if (testOnly) {
      const {server_url, topic, token} = draft.ntfy;
      await rpc('test_ntfy', {ntfy: {server_url, topic, token}});
      toast('已发送测试通知');
    } else {
      config = await rpc('save_config', changes);
      settings();
      status();
      toast('设置已保存并应用');
      await refresh();
    }
  });
}
async function regenerate() {
  if (dirty()) return toast('请先保存或撤销当前更改');
  const sharesRelay = config.relay.enabled && config.relay.url.trim() && !config.relay.token;
  const confirmed = sharesRelay
    ? await ask('重新生成并同步令牌？', '将生成新的访问令牌并自动同步到云中继（' + config.relay.url + '）。旧令牌立即失效，所有手机需重新扫码配对。', '生成并同步')
    : await ask('重新生成访问令牌？', '旧令牌将立即失效，所有手机都需要重新配对。', '重新生成');
  if (!confirmed) return;
  return applyChanges(async () => {
    let message = sharesRelay ? '已生成新令牌并同步到云中继，请重新配对手机' : '已生成新令牌，请重新配对手机';
    try {
      config = await rpc('regenerate_token', {sync_relay: !!sharesRelay});
    } catch (error) {
      if (!sharesRelay) throw error;
      if (!await ask('同步到云中继失败', error.message + '\n\n是否仅更新本机访问令牌？（云中继在两端令牌一致前将无法同步）', '仅更新本机')) return;
      config = await rpc('regenerate_token', {sync_relay: false});
      message = '已仅更新本机令牌，请稍后更新云中继并重新配对手机';
    }
    settings();
    toast(message, true);
    await refresh();
  });
}
async function syncRelay() {
  if (!validate('relay')) return;
  const changed = relayChanged();
  const next = draft.relay.token ? '设置的中继令牌' : '本机访问令牌';
  const confirmed = await ask('同步令牌到云中继？',
    '将用' + next + '覆盖 ' + draft.relay.url + ' 的令牌，同时保存云中继设置。' +
    (changed ? '\n请输入目标中继当前生效的令牌，仅用于本次验证。' : ''), '同步并保存', changed);
  if (!confirmed) return;
  return applyChanges(async () => {
    const unsaved = patch();
    delete unsaved.relay;
    const params = {relay: draft.relay};
    if (changed) params.current_relay_token = confirmed;
    config = await rpc('sync_relay_token', params);
    settings(unsaved);
    status();
    toast('令牌已同步到云中继');
    await refresh();
  });
}

function logRow(line) {
  const match = line.match(/^(\d{4}-\d\d-\d\dT\S+)\s+(?:(INFO|WARN|ERROR|DEBUG)\s+)?(.*)$/);
  const level = match?.[2] || (/failed|could not|timed out/i.test(line) ? 'ERROR' : /unavailable|stale|pending/i.test(line) ? 'WARN' : 'INFO');
  const color = {INFO:'cyan', WARN:'amber', ERROR:'red'}[level] || '';
  const stamp = match && Date.parse(match[1]) ? new Date(match[1]).toLocaleString('sv-SE') : '';
  return `<div><time>${esc(stamp)}</time><b class="${color}">${level}</b><span>${esc(match?.[3] ?? line)}</span></div>`;
}
function renderLogs(next) {
  const list = $('#loglist');
  if (!list || (list.children.length && next.join('\n') === lines.join('\n'))) return;
  lines = next;
  list.innerHTML = lines.length ? lines.map(logRow).join('') : '<section class="empty">暂无日志</section>';
  if (autoScroll) list.scrollTop = list.scrollHeight;
}
async function loadLogs() {
  const previous = lines, list = $('#loglist'), request = refreshSequence;
  const current = () => previous === lines && list === $('#loglist') && request === refreshSequence;
  try {
    const next = await rpc('tail_logs');
    if (current()) renderLogs(next);
  } catch (error) {
    if (current()) toast('读取日志失败，' + error.message, true);
  }
}
async function clearLogs() {
  if (!lines.length) return toast('暂无可清空的日志');
  if (!await ask('清空运行日志？', '当前日志文件与历史轮转日志将被清空。', '清空')) return;
  return applyChanges(async () => {
    await rpc('clear_logs');
    renderLogs([]);
    toast('已清空日志');
  });
}
function about() {
  const summary = hook.error ? '检测失败' : hook.foreign ? '已有其他命令' : hook.stale ? '路径已失效' : hook.installed ? '已安装' : '未安装';
  return header('关于') + `<article class="glass about">
    <div><h1>Mana Moe</h1><p>Windows 伴侣 · v${esc(info.version)}</p>
    ${action('github','GitHub','link','primary')}${action('data','打开数据目录','folder')}</div></article>
    ${panel('monitor','系统设置','',autostart == null ? chip('无法读取开机自启状态','red') : toggle('开机自启','autostart', autostart))}
    ${panel('tools','agy 状态栏钩子','<p>' + esc(hook.error || '通过 agy 状态栏采集额度。替换已有命令前会备份设置。') + '</p>',
      chip(summary, summary === '已安装' ? 'green' : 'amber') + action('repair','修复','tools'))}`;
}
function status() {
  const online = !disconnected && snapshot.daemon.status === 'running';
  $('#status').innerHTML = chip(online ? '运行中 · 端口 ' + config.server.port : '服务离线', online ? 'green' : 'red');
  $('#version').textContent = 'v' + info.version + (online ? '  ·  运行正常' : '  ·  服务离线');
}
let navigating = false, queuedPage;
function openQueuedPage() {
  if (!queuedPage || busy || navigating || $('dialog').onclose) return;
  const target = queuedPage;
  queuedPage = null;
  return navigate(target).catch(fail);
}
async function navigate(target) {
  if (!Object.hasOwn(pages, target) || busy || navigating) return;
  navigating = true;
  try {
    if (dirty() && !await ask('放弃未保存的更改？','离开此页将撤销尚未应用的设置。','放弃并离开')) return;
    const next = await rpc('get_config');
    if (target === 'about') {
      [autostart, hook] = await Promise.all([
        rpc('autostart').catch(() => null),
        rpc('agy_hook').catch(error => ({error: error.message})),
      ]);
    }
    config = next;
    status();
    draft = null;
    page = target;
    if (page !== 'pairing') pairingInfo = null;
    all('[data-page]').forEach(el => el.setAttribute('aria-current', el.dataset.page === page ? 'page' : 'false'));
    content.dataset.page = page;
    content.scrollTop = 0;
    bar.hidden = true;
    bar.innerHTML = '';
    switch (page) {
      case 'overview':
        bar.hidden = false;
        content.innerHTML = header('总览', glyph('refresh','立即刷新额度','refresh') +
          `<div class="segment">${glyph('list','列表视图','list')}${glyph('ring','环形视图','ring')}</div>`) + '<div id="overview"></div>';
        renderOverview();
        break;
      case 'pairing': await loadPairing(); break;
      case 'server': case 'rules': settings(); break;
      case 'logs':
        content.innerHTML = header('日志', toggle('自动滚动','scroll',autoScroll) +
          action('openLogs','打开日志目录','folder') + action('copyLogs','复制','copy') + action('clearLogs','清空','clear')) +
          '<div class="glass" id="loglist" tabindex="0"></div>';
        await loadLogs();
        break;
      case 'about': content.innerHTML = about(); break;
    }
  } finally {
    navigating = false;
    openQueuedPage();
  }
}
window.showPage = target => {
  if (!Object.hasOwn(pages, target)) return;
  queuedPage = target;
  return openQueuedPage();
};
window.setWindowVisible = visible => {
  const wasHidden = !hostVisible;
  hostVisible = !!visible;
  if (hostVisible && page === 'pairing') expirePairing();
  if (hostVisible && wasHidden && !busy && !navigating) refresh().catch(() => {});
};

async function refresh() {
  const request = ++refreshSequence;
  let next;
  try {
    next = await rpc('get_overview');
  } catch {
    if (request !== refreshSequence) return;
    disconnected = true;
    status();
    renderOverview();
    toast('服务离线，正在重试', true);
    return;
  }
  if (request !== refreshSequence) return;
  const previous = snapshot;
  snapshot = next;
  const recovered = disconnected;
  disconnected = false;
  status();
  if (page === 'overview' && (recovered || ['quotas','credits','rules','paths'].some(key =>
    JSON.stringify(previous[key]) !== JSON.stringify(snapshot[key])) || previous.relay.error !== snapshot.relay.error)) renderOverview();
  // settings() resets the draft and replaces even the input being edited.
  const live = page === 'rules' && $('#radar-live-summary');
  if (live && ['status','sources','source_meta','service_status'].some(key =>
    JSON.stringify(previous.radar?.[key]) !== JSON.stringify(snapshot.radar?.[key]))) {
    live.innerHTML = radarSummary(snapshot.radar, $('#radar-live-summary details')?.open);
  }
  if (page === 'about' && !$('#content input')?.disabled) {
    const current = await rpc('autostart').catch(() => null);
    if (request !== refreshSequence) return;
    if (page === 'about' && current !== autostart && !$('#content input')?.disabled) {
      autostart = current;
      content.innerHTML = about();
    }
  }
  tick();
  if (page === 'logs') await loadLogs();
}
async function poll() {
  try {
    if (hostVisible && !document.hidden && !busy && !navigating) await refresh();
  } catch (error) {
    fail(error);
  } finally {
    setTimeout(poll, 3500);
  }
}
async function secretAction(field, id) {
  const input = field.querySelector('input');
  const key = field.dataset.field;
  const button = field.querySelector('[data-action=reveal]');
  const hide = () => {
    input.type = 'password';
    button.innerHTML = icon('eye');
    if (read(draft,key) === '••••••••') input.value = '';
  };
  if (id === 'genRelayToken') {
    return applyChanges(async () => {
      const token = await rpc('generate_token');
      update(key, token);
      field.querySelector('.error').textContent = '';
      input.type = 'text';
      input.value = token;
      button.innerHTML = icon('hide');
      toast('已生成随机中继令牌，点「同步令牌到中继」或「保存并应用」生效', true);
    });
  }
  if (id === 'clear') {
    update(key, '');
    hide();
    input.value = '';
    input.placeholder = key === 'relay.token' ? '留空使用访问令牌' : '已清空';
    field.querySelector('.error').textContent = '';
    return;
  }
  if (id === 'reveal' && input.type === 'text') return hide();
  const current = read(draft, key);
  const text = current === '••••••••' ? await rpc('reveal_secret', {field:key}) : current;
  if (!field.isConnected || current !== read(draft,key)) return;
  if (id === 'copySecret') return text ? copy(text) : toast('尚未设置该字段');
  input.type = 'text';
  input.value = text;
  button.innerHTML = icon('hide');
}
async function click(button) {
  const {action:id, page:target, option, remove} = button.dataset;
  if (target && target !== page) return navigate(target);
  const field = button.closest('[data-field]');
  if (option != null) {
    update(field.dataset.field, option);
    field.querySelectorAll('button').forEach(el => el.setAttribute('aria-pressed', String(el === button)));
    return;
  }
  if (remove != null) {
    update('rules.excluded_windows', excludedWindows().filter((_,i) => i !== +remove));
    $('#exclusions').outerHTML = exclusions();
    return;
  }
  switch (id) {
    case 'list': case 'ring':
      rings = id === 'ring';
      try { if (!preview || location.protocol === 'file:') localStorage.setItem('view',id); } catch {}
      renderOverview();
      break;
    case 'refresh':
      await rpc('refresh_now');
      toast('已请求刷新额度');
      break;
    case 'server': return navigate('server');
    case 'next': return renderPairing((+$('#address').value + 1) % pairingInfo.candidates.length);
    case 'reload': return navigate('pairing');
    case 'copyLink':
      expirePairing();
      if (pairingInfo) return copy(pairingInfo.candidates[+$('#address').value].uri);
      break;
    case 'save': return save(false);
    case 'undo': settings(); break;
    case 'test': return save(true);
    case 'reveal': case 'clear': case 'copySecret': case 'genRelayToken': return secretAction(field,id);
    case 'browse': case 'auto': {
      const name = field.dataset.field.split('.')[0];
      const value = id === 'browse' ? await rpc('browse_file') : name === 'codex' ? 'codex' : '';
      if (value != null && field.isConnected) {
        update(field.dataset.field, value);
        field.parentElement.innerHTML = pathField(name);
      }
      break;
    }
    case 'regenerate': return regenerate();
    case 'syncRelay': return syncRelay();
    case 'openLogs': return rpc('open_logs');
    case 'copyLogs': return lines.length ? copy(lines.join('\n')) : toast('暂无可复制的日志');
    case 'clearLogs': return clearLogs();
    case 'github': return rpc('open_github');
    case 'data': return rpc('open_data_dir');
    case 'repair':
      hook = await rpc('agy_hook', {repair:true});
      if (page === 'about') content.innerHTML = about();
      break;
  }
}
document.addEventListener('click', async event => {
  const button = event.target.closest('button');
  if (!button || button.closest('dialog') || button.disabled || busy || navigating) return;
  button.disabled = true;
  try { await click(button); }
  catch (error) { fail(error); }
  finally {
    button.disabled = false;
    dirtyState();
    openQueuedPage();
  }
});
content.addEventListener('input', async event => {
  const input = event.target;
  const key = input.dataset.key;
  if (input.id === 'address') return renderPairing(+input.value);
  if (input.id === 'exclude' && input.value) {
    update('rules.excluded_windows', excludedWindows([...draft.rules.excluded_windows, input.value]));
    $('#exclusions').outerHTML = exclusions();
    return;
  }
  if (!key) return;
  if (key === 'scroll') {
    autoScroll = input.checked;
    if (autoScroll) $('#loglist').scrollTop = $('#loglist').scrollHeight;
    return;
  }
  if (key === 'autostart') {
    input.disabled = true;
    try { autostart = await rpc('autostart', {enabled: input.checked}); }
    catch (error) { fail(error); }
    input.checked = autostart;
    input.disabled = false;
    return;
  }
  const error = input.closest('.field')?.querySelector('.error');
  if (error) error.textContent = '';
  if (input.closest('.secret') && !input.value) input.placeholder = '已清空';
  update(key, input.type === 'checkbox' ? input.checked : input.type === 'number' ? input.valueAsNumber : input.value);
});
async function start() {
  $('#brand').src = location.protocol === 'file:' ? '../mana-moe.ico' : 'mana-moe.ico';
  $('nav').innerHTML = Object.keys(pages).filter(name => name !== 'about').map(name =>
    `<button class="plain" data-page="${name}">${icon(name)}${pages[name]}</button>`).join('');
  $('[data-page=about]').innerHTML = icon('about') + '关于';
  [info, snapshot] = await Promise.all([rpc('app_info'), rpc('get_overview')]);
  const initial = query.get('page');
  await navigate(Object.hasOwn(pages, initial) ? initial : 'overview');
  setInterval(tick, 1000);
  setTimeout(poll, 3500);
  await Promise.all(Array.from(document.images, image => image.decode().catch(() => {})));
  await document.fonts.ready;
  const ready = () => {
    document.documentElement.dataset.ready = 'true';
    post({method: 'ready'});
  };
  // Only screenshots need painted frames. A hidden WebView can suspend them.
  if (preview) requestAnimationFrame(() => requestAnimationFrame(ready));
  else ready();
}
start().catch(error => {
  fail(error);
  content.innerHTML = '<div class="empty">服务暂时不可用，正在重试</div>';
  setTimeout(() => location.reload(), 5000);
});
