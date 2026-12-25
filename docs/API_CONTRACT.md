# Mana Moe 接口契约（v1）

PC 伴侣与 Linux 中继使用 UTF-8 JSON，时间戳为 Unix 秒。除 `GET /api/v1/health` 外，请求都应携带一个 `Authorization: Bearer <token>` 请求头。写入请求使用 JSON 对象，PC 上限 1 MiB，中继上限 2 MiB。PC 默认监听 `0.0.0.0:18745`，明文 HTTP 仅限可信局域网。中继对外使用 HTTPS。

## 配对链接

二维码与复制链接使用同一种 URI。以下令牌为占位符。

```text
manamoe://pair?v=1&lan=http%3A%2F%2Fpc.example.org%3A18745&remote=https%3A%2F%2Frelay.example.org&token=EXAMPLE&name=PC
```

- `manamoe://pair` 后直接接查询串，无路径或片段。参数值按 UTF-8 表单编码，先按 `&` 和首个 `=` 分割再解码。字面加号写作 `%2B`。拒绝未知键、重复键、控制字符、格式字符和替换字符。
- 必填 `v=1`、`lan`、`token`。令牌长度 1–512 个 UTF-16 代码单元，不含空白。可选 `name` 去除首尾空白后最多 64 个 Unicode 码点。
- `lan` 和可选的非空 `remote` 是 HTTP 或 HTTPS 基础地址，必须含主机，不能含用户信息、查询或片段。显式端口为 1–65535。客户端追加 API 路径。
- 手机只保存一个令牌。PC 仅在中继启用、地址有效且中继令牌为空或与服务令牌一致时附加 `remote`。用户确认后覆盖两个地址和令牌，缺少 `remote` 时清空远程地址。真实链接不可写入日志。

## `GET /api/v1/health`

```json
{"ok":true,"app":"mana-moe-daemon","version":"1.1.0","server_time":1795590000}
```

中继的 `app` 为 `mana-moe-relay`，另含 `pc_online`、`pc_last_push_at`、`fcm_enabled`、`fcm_devices`、`fcm_last_delivery_at`、`fcm_last_error`。两端的 `version` 均取自各自的 Cargo 包版本。接口路径 `v1`、快照 `schema_version: 1` 和配对 `v=1` 各自表示协议版本，不随应用版本递增。Android 1.1.0 的 versionCode 为 113。

## `GET /api/v1/snapshot`
```json
{
  "schema_version": 1,
  "generated_at": 1795590000,
  "daemon": {
    "status": "running",
    "stale": false,
    "poll_latency_seconds": 1.18,
    "last_codex_sample_at": 1795589999,
    "last_antigravity_sample_at": 1795589950,
    "ntfy_mode": "always",
    "ntfy_enabled": true,
    "ntfy_last_delivery_at": 1795580000,
    "ntfy_last_error": null
  },
  "quotas": [
    {
      "id": "codex:codex:secondary:10080",
      "provider": "codex",
      "group": "Codex",
      "label": "Codex · 每周额度",
      "window_label": "每周额度",
      "duration_minutes": 10080,
      "remaining_percent": 2.0,
      "resets_at": 1795788361,
      "reset_status": "scheduled",
      "source": "codex_rpc",
      "observed_at": 1795589999,
      "stale": false,
      "muted": false,
      "pinned": true
    },
    {
      "id": "antigravity:gemini-weekly",
      "provider": "antigravity",
      "group": "Gemini",
      "label": "Gemini · 每周额度",
      "window_label": "每周额度",
      "duration_minutes": 10080,
      "remaining_percent": 93.8,
      "resets_at": 1796100000,
      "reset_status": "scheduled",
      "source": "antigravity_statusline",
      "observed_at": 1795589950,
      "stale": false,
      "muted": false,
      "pinned": true
    }
  ],
  "credits": {
    "codex_credits": {"status":"unavailable","has_credits":false,"unlimited":false,"balance":null,"plan_type":null,"observed_at":null},
    "codex_reset_credits": {
      "status": "ok",
      "available_count": 1,
      "unknown_expiry_count": 0,
      "items": [
        {
          "id": "cred_hash_01",
          "expires_at": 1795849200,
          "label": "Codex 重置券"
        }
      ]
    },
    "antigravity_ai_credits": {
      "status": "ok",
      "remaining_amount": 42.0,
      "plan_tier": "Pro",
      "use_g1_credits": false,
      "observed_at": 1795589950
    }
  },
  "radar": {
    "status": "ok",
    "updated_at": 1795589800,
    "sources": {
      "home": {"status": "ok", "last_success_at": 1795589800, "last_error": null},
      "ratings": {"status": "ok", "last_success_at": 1795589800, "last_error": null},
      "speed": {"status": "ok", "last_success_at": 1795589800, "last_error": null}
    },
    "reset_ledger": [
      {"title": "...", "date": "2026-11-25", "detail": "...", "url": "https://codexradar.com/..."}
    ],
    "news": [
      {"title": "...", "published_at": "2026-11-25 12:00", "summary": "...", "url": "https://..."}
    ],
    "ratings": [
      {"model": "gpt-5.6-sol", "score": 4.8, "sample_count": 120}
    ],
    "speed": [
      {"model": "gpt-5.6-sol", "tokens_per_second": 95.2, "window": "5m"}
    ]
  },
  "recent_events": [
    {
      "event_id": "evt_abc123",
      "provider": "codex",
      "kind": "drop",
      "priority": 4,
      "title": "Codex 额度下降提醒",
      "message": "Codex · 每周额度：5% → 2%",
      "created_at": 1795589000,
      "delivered_ntfy": true
    }
  ]
}
```

以上为启用 Radar 后的示例。PC 默认返回 `radar.status = "disabled"`，不访问第三方站点。客户端应区分未启用、暂不可用和没有新内容。单个额度的 `stale` 表示该项采样过期，不能据此推断额度为零。中继尚未收到快照时返回 `daemon.status = "waiting_for_pc"`，超过 90 秒未收到 PC 同步时将已有快照标为 `pc_offline` 和 `stale: true`。

## 事件、设置与校准

| 请求 | 请求体与响应 |
| --- | --- |
| `GET /api/v1/events?since=0&limit=50` | 返回 `{"events":[...]}`，字段同 `recent_events`，最新在前。仅取 `created_at > since`，按 `event_id` 去重。默认 50，范围 1–200。中继只查询快照合并后的最近 50 条 |
| `GET /api/v1/settings` | 返回 `ntfy` 和 `rules`，包括只读的 `ntfy.topic_configured`。不应包含令牌或主题 |
| `PATCH /api/v1/settings` | 例如 `{"ntfy":{"mode":"fallback","fallback_timeout_seconds":180}}`。模式为 `off`、`always` 或 `fallback`，超时为 1–86400 秒。规则字段见[设置白名单](../server/crates/mana-core/src/config.rs)。PC 校验后保存并返回更新后的公开设置 |
| `POST /api/v1/client/heartbeat` | 发送 `{"client_id":"android-primary"}`，标识使用 1–128 位 ASCII 字母、数字、下划线或连字符。返回 `ok` 和 `server_time`，供 ntfy 兜底判断 |
| `POST /api/v1/test-push` | 发送 `{"channel":"both"}`。PC 接受 `both`、`ntfy`、`event`，返回 `ok`、`event_id`、`ntfy_sent`。中继另支持 `fcm`，并返回 `fcm_sent`、`fcm_devices`、`fcm_error` |

`POST /api/v1/antigravity/ingest` 接收经过筛选的 `statusLine` 对象（`product` 为 `antigravity`，`quota` 为对象），或以下手动校准数据。返回 `ok`、`updated_buckets`、`observed_at`。不要传入原始账号或会话信息。

```json
{
  "source": "manual",
  "plan_tier": "Pro",
  "ai_credits_remaining": 42,
  "buckets": [
    {"bucket_id":"gemini-5h","label":"Gemini","group":"Gemini","duration_minutes":300,"remaining_percent":75,"resets_at":1795608000}
  ]
}
```

## 中继专用接口

### `POST /api/v1/relay/token`

用当前中继令牌鉴权，提交 `{"token":"<新令牌>"}`。新令牌必须是 16–256 字节的字符串，每个字节均在 `0x21`–`0x7E` 范围内。空格、控制字符和非 ASCII 字符均不允许，不会自动去除首尾空白。

成功返回 HTTP 200 和 `{"ok":true,"server_time":1795590000,"persisted":"config"}`。新令牌立即生效，重复提交相同的有效令牌也会成功。`persisted` 为 `config` 表示已写入 `config.json`，为 `state` 表示改存到 `relay-state.json`。重启时，只有配置中的令牌未变才沿用状态文件中的令牌。响应不返回令牌或 `auth_override`。

当前令牌缺失或错误时返回 401。新令牌格式无效时返回 400。两处均无法保存时返回 500 和 `{"error":"state unavailable"}`，原令牌继续有效。

### `POST /api/v1/relay/push`

PC 主动上传 `snapshot` 和 `settings` 两个对象，仅发送公开设置。响应示例如下。

```json
{
  "ok": true,
  "server_time": 1795590000,
  "pending_commands": [{"type":"settings_patch","payload":{"ntfy":{"mode":"off"}},"queued_at":1795589990}],
  "client_heartbeats": {"android-primary":1795589990},
  "fcm_status": {"enabled":false,"devices":0,"failed_event_ids":[],"last_delivery_at":null,"last_error":null}
}
```

通过中继提交的设置、校准及需要 PC 发送的测试请求分别排队为 `settings_patch`、`antigravity_ingest`、`test_push`。中继接收成功时 PC 可能还未执行。同步响应取出待办命令和 FCM 失败事件 ID，PC 按策略尝试 ntfy 补发。请检查后续快照确认结果。

### `POST /api/v1/fcm/register`

手机提交 `client_id`、`device` 和 `fcm_token`。令牌去除首尾空白后需 20–512 个字符。中继按客户端 ID 更新注册，返回 `ok`、`server_time`、`fcm_enabled` 和 `registered_devices`。即使 FCM 未启用也可保存注册信息。不要在反馈中附上真实请求体。

## 错误处理

鉴权失败返回 HTTP 401，PC 对连续鉴权失败的来源可能返回 429。无效输入通常返回 400，未知路由返回 404。客户端应先检查状态码，避免把错误响应当作空快照。
