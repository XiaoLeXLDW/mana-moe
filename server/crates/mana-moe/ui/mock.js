// Isolated local preview. Nothing here reads native configuration or sends requests.
if (new URLSearchParams(location.search).get('mock') === '1') {
  const mask = '••••••••';
  const now = Math.floor(Date.now() / 1000);
  const quotas = [
    ['codex:codex:secondary:10080', 'Codex', '每周额度', 74, 178742],
    ['antigravity:gemini-5h', 'Gemini', '5 小时额度', 100, 17920],
    ['antigravity:gemini-weekly', 'Gemini', '每周额度', 82.6, 592980],
    ['antigravity:3p-5h', '第三方模型', '5 小时额度', 80.1, 11552],
    ['antigravity:3p-weekly', '第三方模型', '每周额度', 76.9, 375310],
  ].map(([id, group, period, remaining_percent, seconds]) => ({
    id, group, provider: id.split(':')[0], remaining_percent,
    label: group + ' · ' + period, resets_at: now + seconds,
  }));
  const config = {
    server: {host: '0.0.0.0', port: 18745, token: mask},
    relay: {enabled: true, url: 'https://relay.example.com', token: mask, interval_seconds: 5},
    ntfy: {server_url: 'https://ntfy.sh', topic: mask, token: mask, mode: 'fallback', fallback_timeout_seconds: 180},
    codex: {executable: 'codex'}, antigravity: {executable: ''}, radar: {enabled: true},
    rules: {
      quota_drop_step_percent: 3, low_quota_threshold_percent: 20, low_quota_drop_step_percent: 1,
      short_window_drop_step_percent: 10, short_window_low_drop_step_percent: 5,
      reset_notifications_enabled: true, reset_time_notifications_enabled: true,
      credit_expiry_notifications_enabled: true, radar_notifications_enabled: true,
      excluded_windows: [quotas[3].id], quiet_hours: {enabled: true, start: '01:00', end: '08:00'},
    },
  };
  const secrets = {server: 'EXAMPLE', relay: 'EXAMPLE', ntfy: 'TEST', topic: 'mana-moe-alerts'};
  const relayBase = url => url.replace(/\/+$/, '');
  const relayTokens = new Map();
  const relayToken = url => relayTokens.get(relayBase(url)) ?? 'EXAMPLE';
  function checkRelay(relay) {
    const url = relay.url ?? config.relay.url;
    const changed = relayBase(url) !== relayBase(config.relay.url);
    if (changed && url && (config.relay.url || secrets.relay) &&
        (!relay.token || relay.token === mask || relay.token === (secrets.relay || secrets.server))) {
      throw new Error('relay.token: 更换中继地址时请填写或生成不同的新中继令牌');
    }
    return changed;
  }
  function generateToken() {
    const bytes = crypto.getRandomValues(new Uint8Array(32));
    return btoa(String.fromCharCode(...bytes)).replaceAll('+','-').replaceAll('/','_').replaceAll('=','');
  }
  function rotateRelay(next, current = secrets.relay || secrets.server, url = config.relay.url) {
    if (current !== relayToken(url)) throw new Error('云中继鉴权失败（HTTP 401）：目标中继当前令牌不匹配');
    relayTokens.set(relayBase(url), next);
  }
  const messages = [
    'INFO   Tray started', 'INFO   Listening on port 18745', 'INFO   Tray icon registered',
    'INFO   agy hook installed', 'INFO   Codex sample received', 'INFO   agy sample received',
    'INFO   Relay connected', 'INFO   Quota snapshot updated', 'WARN   agy sample unavailable',
    'INFO   Manual refresh requested', 'INFO   agy sample recovered', 'ERROR  Relay sync failed (timeout)',
    'INFO   Relay sync recovered', 'INFO   FCM device registered', 'INFO   Codex sample received',
    'INFO   ntfy test delivered', 'INFO   Quota snapshot updated',
  ].map((message, i) => new Date((now - 181 + i * 11) * 1000).toISOString() + ' ' + message);
  let autostart = true;

  // The desktop preview supplies the initial QR and matching link from Rust.
  let previewPairing = window.previewPairing;
  function placeholder(seed) {
    let path = '';
    for (let x = 0; x < 41; x++) {
      for (let y = 0; y < 41; y++) {
        const r = Math.max(Math.min(x, 40 - x), Math.min(y, 40 - y));
        const finder = r < 8 && (x < 8 || y < 8);
        const square = Math.max(Math.abs(Math.min(x, 40 - x) - 3), Math.abs(Math.min(y, 40 - y) - 3));
        if (finder ? square === 3 || square < 2 : Math.sin(172 * x + 233 * y + x * y + seed.charCodeAt(x)) > 0) {
          path += 'M' + x + ' ' + y + 'h1v1h-1z';
        }
      }
    }
    return '<svg xmlns="http://www.w3.org/2000/svg" viewBox="-4 -4 49 49"><path d="' + path + '"/></svg>';
  }

  window.mockRpc = async (method, params) => {
    switch (method) {
      case 'app_info': return {version: window.previewVersion || '1.1.1', github: 'https://github.com/XiaoLeXLDW/mana-moe'};
      case 'get_config': return structuredClone(config);
      case 'save_config':
        if (params.relay) checkRelay(params.relay);
        for (const [section, fields] of Object.entries(structuredClone(params))) {
          if (fields.quiet_hours) fields.quiet_hours = {...config[section].quiet_hours, ...fields.quiet_hours};
          if ('token' in fields && fields.token !== mask) {
            secrets[section] = fields.token;
            fields.token = fields.token ? mask : '';
          }
          if ('topic' in fields && fields.topic !== mask) {
            secrets.topic = fields.topic;
            fields.topic = fields.topic ? mask : '';
          }
          Object.assign(config[section], fields);
        }
        return structuredClone(config);
      case 'reveal_secret': return params.field === 'ntfy.topic' ? secrets.topic : secrets[params.field.split('.')[0]];
      case 'generate_token': return generateToken();
      case 'regenerate_token': {
        const next = generateToken();
        if ((params.sync_relay ?? true) && config.relay.enabled && config.relay.url && !secrets.relay) rotateRelay(next);
        secrets.server = next;
        return structuredClone(config);
      }
      case 'sync_relay_token': {
        if (checkRelay(params.relay) && !/^[!-~]+$/.test(params.current_relay_token || '')) {
          throw new Error('请输入目标中继当前生效的令牌');
        }
        const token = params.relay.token === mask || params.relay.token == null ? secrets.relay : params.relay.token;
        rotateRelay(token || secrets.server, params.current_relay_token || undefined, params.relay.url);
        return window.mockRpc('save_config', {relay: params.relay});
      }
      case 'get_overview':
        return {
          quotas, rules: config.rules, paths: {codex: true, antigravity: true},
          relay: {enabled: config.relay.enabled, last_sync_at: now - 3, fcm_devices: 1,
            error: relayToken(config.relay.url) === (secrets.relay || secrets.server) ? null : '鉴权失败'},
          daemon: {status: 'running', last_codex_sample_at: now - 12, last_antigravity_sample_at: now - 30, ntfy_mode: config.ntfy.mode},
          credits: {codex_reset_credits: {available_count: 2}, antigravity_ai_credits: {remaining_amount: 420}},
        };
      case 'tail_logs': return messages.slice();
      case 'clear_logs': messages.length = 0; return true;
      case 'get_pairing': {
        const issued = Math.floor(Date.now() / 1000);
        if (previewPairing?.expires_at > issued) {
          const initial = previewPairing;
          previewPairing = null;
          return initial;
        }
        const ttl_seconds = 300;
        const expires_at = issued + ttl_seconds;
        const code = generateToken();
        const {enabled, url} = config.relay;
        const remote = enabled && url && (!secrets.relay || secrets.relay === secrets.server);
        const candidates = [20, 21].map((last, i) => {
          const ip = [192, 168, 1, last].join('.');
          const lan = 'http://' + ip + ':' + config.server.port;
          const params = new URLSearchParams({v: '2', lan});
          if (remote) params.set('remote', relayBase(url));
          params.set('code', code);
          params.set('exp', expires_at);
          params.set('name', 'MY-PC');
          return {name: 'MY-PC', lan, label: i ? 'Wi-Fi' : '以太网', svg: placeholder(i + code),
            uri: 'manamoe://pair?' + params};
        });
        return {candidates, expires_at, ttl_seconds};
      }
      case 'autostart': return autostart = params.enabled ?? autostart;
      case 'agy_hook': return {installed: true, stale: false, foreign: false};
      case 'browse_file': return null;
      case 'copy_to_clipboard': return navigator.clipboard.writeText(params.text);
      default: return true;
    }
  };
}
