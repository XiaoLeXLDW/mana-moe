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

  const radarSources = [
    ['openai_summary', 'OpenAI 状态概览', 'status.openai.com', 'codex', 'openai_official', 5, 'official'],
    ['openai_incidents', 'OpenAI 官方事故', 'status.openai.com', 'codex', 'openai_official', 1, 'official'],
    ['openai_atom', 'OpenAI 事故组件流', 'status.openai.com', 'codex', 'openai_official', 1, 'official'],
    ['google_cloud_incidents', 'Google Cloud 状态', 'status.cloud.google.com', 'antigravity', 'google_official', 0, 'official'],
    ['google_workspace_incidents', 'Google Workspace Gemini 状态', 'www.google.com', 'antigravity', 'google_official', 0, 'official'],
    ['antigravity_releases', 'Antigravity 官方发布', 'antigravity.google', 'antigravity', 'google_official', 4, 'official'],
    ['antigravity_blog', 'Antigravity 官方博客', 'antigravity.google', 'antigravity', 'google_official', 3, 'official'],
    ['home', 'Codex Radar', 'codexradar.com', 'codex', 'radar_network', 42],
    ['ratings', 'Codex Radar 评分', 'codexradar.com', 'codex', 'radar_network', 8],
    ['speed', 'Agent Speed (速蹬)', 'speed-api.codexradar.com', 'both', 'radar_network', 12],
    ['geminiradar_ledger', 'Gemini Radar 台账', 'geminiradar.com', 'antigravity', 'radar_network', 6],
    ['geminiradar_home', 'Gemini Radar 资讯', 'geminiradar.com', 'antigravity', 'radar_network', 10],
    ['geminiradar_iq', 'Gemini Radar 基准', 'geminiradar.com', 'antigravity', 'radar_network', 4],
    ['nextreset_codex', 'NextReset.org Codex', 'nextreset.org', 'codex', 'nextreset_org', 7],
    ['nextreset_gemini', 'NextReset.net Gemini', 'nextreset.net', 'antigravity', 'nextreset_net', 5],
    ['codex_reset', 'Codex Reset', 'codex-reset.com', 'codex', 'codex_reset', 3],
    ['reset_tracker', 'Reset Tracker', 'reset-tracker.com', 'both', 'reset_tracker', 6],
    ['didcodexreset', 'Did Codex Reset', 'didcodexreset.com', 'codex', 'didcodexreset_family', 4],
    ['agyreset', 'Agy Reset', 'agyreset.com', 'antigravity', 'didcodexreset_family', 3],
    ['resetbell_codex', 'ResetBell Codex', 'resetbell.dev', 'codex', 'resetbell', 8],
    ['resetbell_gemini', 'ResetBell Gemini', 'resetbell.dev', 'antigravity', 'resetbell', 3],
    ['antigravity_resets', 'Antigravity Resets', 'antigravity-resets.com', 'antigravity', 'antigravity_resets', 4],
    ['tokrate_speed', 'Tokrate 独立测速', 'tokrate.dev', 'both', 'tokrate', 15],
  ];
  function radarSnapshot(enabled) {
    const status = enabled ? 'ok' : 'disabled';
    const updated_at = enabled ? now - 120 : null;
    const health = {status, last_success_at: updated_at, last_error: null};
    const sources = {home: {...health}, ratings: {...health}, speed: {...health}};
    const source_meta = Object.fromEntries(radarSources.map(([id, name, domain, provider, operator_group, count, tier = 'community']) =>
      [id, {name, domain, provider, operator_group, tier, ...health, stale: false, item_count: enabled ? count : 0}]));
    const base = {status, updated_at, sources, source_meta};
    const from = source => ({source, source_name: source_meta[source].name});
    const stamp = time => new Date((time + 8 * 3600) * 1000).toISOString().slice(0, 16).replace('T', ' ');
    const service_status = {
      codex: {status: enabled ? 'operational' : 'unknown', label: 'OpenAI Codex 官方状态' + (enabled ? '正常' : '未知'), source: 'openai_status',
        scope: 'Codex Web/API/CLI/IDE/Desktop', active_incidents: 0, observed_at: updated_at},
      antigravity: {status: enabled ? 'operational' : 'unknown', label: 'Google 官方状态' + (enabled ? '正常' : '未知') + '（企业版/Gemini 范围）', source: 'google_status',
        scope: 'Antigravity Enterprise / Gemini Code Assist / Vertex / Workspace', active_incidents: 0, observed_at: updated_at},
    };
    if (!enabled) return {...base, service_status, tracks: [], incidents: [], reset_ledger: [], news: [], ratings: [], speed: []};
    const reset_ledger = [
      {id: 'evt_codex_reset', provider: 'codex', product: 'codex', kind: 'direct_reset', phase: 'confirmed',
        ledger_event: 'stationmaster:demo', ledger_kind: 'direct', date_basis: 'ledger', confirmation: 'owner',
        title: 'Codex 额度重置', date: stamp(now - 3600).slice(0, 10), detail: '多站监测到额度恢复，实际到账以个人额度页为准。',
        importance: 'high', verification: 'corroborated', ...from('home'), reported_by: ['home','codex_reset','nextreset_codex'],
        independent_evidence_count: 3, primary_verified: false, url: 'https://codex-reset.com/timeline',
        evidence_urls: ['https://codex-reset.com/timeline','https://nextreset.org/','https://codexradar.com/'],
        published_at: stamp(now - 3600), published_at_epoch: now - 3600},
      {id: 'evt_agy_reset', provider: 'antigravity', product: 'antigravity', kind: 'direct_reset', phase: 'observed',
        title: 'Antigravity 额度恢复', date: stamp(now - 7200).slice(0, 10), detail: 'Gemini Radar 站方观察到额度恢复。',
        importance: 'high', verification: 'curated', ...from('geminiradar_ledger'), reported_by: ['geminiradar_ledger'],
        independent_evidence_count: 1, primary_verified: false, url: 'https://geminiradar.com/',
        evidence_urls: ['https://geminiradar.com/'], published_at: stamp(now - 7200), published_at_epoch: now - 7200},
    ];
    const tracks = reset_ledger.map(item => ({
      id: item.provider + ':hard_reset', provider: item.provider, track: 'hard_reset',
      state: item.phase === 'confirmed' ? 'completed' : item.phase, headline: item.title, detail: item.detail,
      verification: item.verification, independent_evidence_count: item.independent_evidence_count,
      reported_by: item.reported_by, url: item.url, updated_at: item.published_at,
    }));
    const incidents = [
      {id: 'openai:01MA5BNV2RZZF6BR4WXDGV5ECD', provider: 'codex', product: 'codex', title: 'Codex 代码审查延迟',
        status: 'resolved', impact: 'minor', summary: '服务已恢复。', source: 'openai_status', source_name: 'OpenAI 官方状态',
        kind: 'incident', verification: 'official', reported_by: ['openai_incidents','openai_atom'],
        started_at: stamp(now - 86400), started_at_epoch: now - 86400, updated_at: stamp(now - 83400),
        updated_at_epoch: now - 83400, resolved_at: stamp(now - 83400), active: false,
        url: 'https://status.openai.com/incidents/01MA5BNV2RZZF6BR4WXDGV5ECD'},
    ];
    const news = [
      {id: 'news_agy_release', title: 'Antigravity CLI 更新', summary: '优化额度显示。', url: 'https://antigravity.google/docs/changelog/',
        importance: 'normal', provider: 'antigravity', product: 'antigravity', kind: 'release', phase: 'announced',
        verification: 'official', ...from('antigravity_releases'), reported_by: ['antigravity_releases'],
        evidence_urls: ['https://antigravity.google/docs/changelog/'],
        independent_evidence_count: 1, primary_verified: false, published_at: stamp(now - 1800), published_at_epoch: now - 1800},
    ];
    const ratings = [
      {model: 'gpt-6-astra-max', score: 8.8, sample_count: 8, provider: 'codex', ...from('ratings'),
        scale: 10, metric: 'community_rating'},
      {model: 'gemini-4-hydrogen-high', score: 150, sample_count: 60, provider: 'antigravity', ...from('geminiradar_iq'),
        scale: 150, metric: 'benchmark_iq'},
    ];
    const speed = [
      {model: 'gpt-6.3-astra', tokens_per_second: 35.56, window: '5m', provider: 'codex', ...from('speed'),
        samples: 2480, devices: 148, low_sample: false},
      {model: 'gpt-6.3-astra', tokens_per_second: 40.4, window: '24h', provider: 'codex', ...from('tokrate_speed'),
        samples: 1214, devices: 14, low_sample: false},
    ];
    return {...base, service_status, tracks, incidents, reset_ledger, news, ratings, speed};
  }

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
      case 'app_info': return {version: window.previewVersion || '1.2.0', github: 'https://github.com/XiaoLeXLDW/mana-moe'};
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
          radar: radarSnapshot(config.radar.enabled),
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
