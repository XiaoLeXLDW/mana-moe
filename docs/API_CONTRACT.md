# Mana Moe 接口契约（v1）

PC 伴侣与 Linux 中继使用 UTF-8 JSON，时间戳为 Unix 秒。除 `GET /api/v1/health` 和 PC 的 `POST /api/v1/pairing/exchange` 外，请求都应携带一个 `Authorization: Bearer <token>` 请求头。写入请求使用 JSON 对象，PC 默认上限 1 MiB，中继上限 2 MiB。PC 默认监听 `0.0.0.0:18745`，明文 HTTP 仅限可信局域网。中继对外使用 HTTPS。

## 配对链接

PC 界面的二维码与复制链接使用 v2。方括号内的 `remote` 参数可省略。

```text
manamoe://pair?v=2&lan=<LAN_URL>[&remote=<REMOTE_URL>]&code=<ONE_TIME_CODE>&exp=<UNIX_SECS>&name=<PC_NAME>
```

- v2 链接不含 `token`。PC 将 32 字节安全随机数按 Base64 `URL_SAFE_NO_PAD` 编码为 43 个字符的 `code`。`exp` 是到期时间（Unix 秒）。配对码有效期为 300 秒，只能成功兑换一次。
- 同一次签发的所有网卡地址共用一个配对码。刷新会签发新码，PC 仅在内存中保留最近 16 个未过期且未使用的码。退出 PC 伴侣或更换 PC 访问令牌后，所有未使用的配对码立即失效。

离线命令 `mana-moe pair --show-token`（别名 `mana-moe pair --show`）保留 v1，链接直接包含完整访问令牌，无需兑换。以下令牌是占位符，回环地址仅供示例，手机配对时请使用可访问的 PC 地址。

```text
manamoe://pair?v=1&lan=http%3A%2F%2F127.0.0.1%3A18745&remote=https%3A%2F%2Frelay.example.org&token=EXAMPLE&name=PC
```

- `manamoe://pair` 后直接接查询串，无路径或片段。参数值按 UTF-8 表单编码，先按 `&` 和首个 `=` 分割再解码。字面加号写作 `%2B`。拒绝未知键、重复键、控制字符、格式字符和替换字符。
- v1 必填 `v=1`、`lan`、`token`。令牌长度 1–512 个 UTF-16 代码单元，不含空白。可选 `name` 去除首尾空白后最多 64 个 Unicode 码点。
- `lan` 和可选的非空 `remote` 是 HTTP 或 HTTPS 基础地址，必须含主机，不能含用户信息、查询或片段。显式端口为 1–65535。Android 仅允许 `lan` 对私网 IP 或回环地址使用 HTTP，`remote` 使用 HTTP 时限回环地址。客户端追加 API 路径。
- 手机只保存一个令牌。PC 仅在中继启用、地址有效且中继令牌为空或与服务令牌一致时附加 `remote`。用户确认后覆盖两个地址和令牌，缺少 `remote` 时清空远程地址。真实链接不可写入日志。

## `POST /api/v1/pairing/exchange`

用户核对并确认 v2 链接后，手机向 `lan` 指向的 PC 提交 `{"code":"..."}`，无需 Bearer 令牌。请求体上限 4096 字节，读取超时为 10 秒。不要将配对码发给中继。

成功返回 HTTP 200 和 `Cache-Control: no-store`。当中继与 PC 共用令牌且满足上述条件时，响应还会附带 `remote`。

```json
{"ok":true,"token":"...","name":"..."}
```

请求体超限、读取超时、JSON 格式错误或缺少字符串字段 `code` 时返回 400。配对码无效、过期或已使用均返回 401。PC 按来源 IP 合并统计配对码兑换和 Bearer 鉴权的失败次数。30 秒内连续失败 16 次后，限流期间返回 429。

## `GET /api/v1/health`

```json
{"ok":true,"app":"mana-moe-daemon","version":"1.1.1","server_time":1795590000}
```

中继的 `app` 为 `mana-moe-relay`，另含 `pc_online`、`pc_last_push_at`、`fcm_enabled`、`fcm_devices`、`fcm_last_delivery_at`、`fcm_last_error`。两端的 `version` 均取自各自的 Cargo 包版本。接口路径 `v1`、快照 `schema_version: 1` 和配对 `v=1` 或 `v=2` 各自表示协议版本，不随应用版本递增。Android 1.1.1 的 `versionCode` 为 114。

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

以上为启用 Radar 后的示例。PC 默认返回 `radar.status = "disabled"`，不访问第三方站点。客户端应区分未启用、暂不可用和没有新内容。单个额度的 `stale` 表示该项采样过期，不能据此推断额度为零。中继尚未收到快照时返回 `daemon.status = "waiting_for_pc"`。超过[同步超时](#post-apiv1relaypush)后，中继将已有快照标为 `pc_offline` 和 `stale: true`。

## 事件、设置与校准

| 请求 | 请求体与响应 |
| --- | --- |
| `GET /api/v1/events?since=0&limit=50` | 返回 `{"events":[...]}`，字段同 `recent_events`，最新在前。仅取 `created_at > since`，按 `event_id` 去重。默认 50，范围 1–200。中继只查询快照合并后的最近 50 条 |
| `GET /api/v1/settings` | 返回 `ntfy` 和 `rules`，包括只读的 `ntfy.topic_configured`。不应包含令牌或主题 |
| `PATCH /api/v1/settings` | 例如 `{"ntfy":{"mode":"fallback","fallback_timeout_seconds":180}}`。模式为 `off`、`always` 或 `fallback`，超时为 1–86400 秒。规则字段见[设置白名单](../server/crates/mana-core/src/config.rs)。`rules.quiet_hours` 按字段合并，省略的字段保留原值。PC 校验后保存并返回更新后的公开设置 |
| `POST /api/v1/client/heartbeat` | 发送 `{"client_id":"android-primary"}`，标识使用 1–128 位 ASCII 字母、数字、下划线或连字符。返回 `ok` 和 `server_time`，供 ntfy 兜底判断 |
| `POST /api/v1/test-push` | 发送 `{"channel":"both"}`。PC 接受 `both`、`ntfy`、`event`，返回 `ok`、`event_id`、`ntfy_sent`。中继另支持 `fcm`，仅 `both` 和 `fcm` 触发 FCM。中继返回 `fcm_sent`（至少一台成功）、`fcm_devices`、`fcm_error`、`queued` 和 `command_id`。`event` 仅记录事件，`ntfy` 和 `both` 将同一 `event_id` 放入 PC 命令的 `payload`，PC 记录事件时应沿用此 ID |

`POST /api/v1/antigravity/ingest` 接收经过筛选的 `statusLine` 对象（`product` 为 `antigravity`，`quota` 为对象），或以下手动校准数据。返回 `ok`、`updated_buckets`（归一化后的有效桶数）、`observed_at`。中继还返回 `queued` 和 `command_id`，只有积分更新时也会排队。无有效更新时返回 `queued: false` 和 `command_id: null`。不要传入原始账号或会话信息。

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

PC 主动上传 `snapshot` 和 `settings` 两个对象，仅发送公开设置。可选字段相互独立。

| 请求字段 | 含义 |
| --- | --- |
| `ack_command_ids` | 字符串数组。只移除已确认的 `command_id`，其余命令继续出现在 `pending_commands` 中 |
| `ack_failed_event_ids` | 字符串数组。只移除 PC 已处理的失败事件 ID，其余继续出现在 `fcm_status.failed_event_ids` 中 |
| `sync_interval_secs` | PC 同步间隔，整数 3–86400 秒。在线超时为 `max(90, 3 × sync_interval_secs)` 秒，最多 259200 秒。省略时恢复 90 秒 |

启用确认机制的 PC 从首次同步起就应携带两个数组，无需确认时传 `[]`。重复确认或未知 ID 不影响其他记录。省略某一数组时，中继兼容旧 PC，返回并清空该数组对应的队列。字段类型或区间错误返回 HTTP 400，保留两队列。响应示例如下。

```json
{
  "ok": true,
  "server_time": 1795590000,
  "pending_commands": [{"command_id":"cmd_abc123","type":"settings_patch","payload":{"ntfy":{"mode":"off"}},"queued_at":1795589990}],
  "client_heartbeats": {"android-primary":1795589990},
  "fcm_status": {"enabled":false,"devices":0,"failed_event_ids":[],"last_delivery_at":null,"last_error":null}
}
```

设置、校准和需要 PC 发送的测试请求分别排队为 `settings_patch`、`antigravity_ingest`、`test_push`。每条命令的 `command_id` 唯一，重试和中继重启后保持不变。PC 应按 ID 去重，处理完成后再确认。`queued: true` 仅表示已入队，执行结果请查看后续快照。

首份快照建立 FCM 基线，包括空快照。后续同步每轮最多处理 5 条待推送事件。任一设备最终失败时，中继保留该事件 ID 供 PC 按策略尝试 ntfy 补发。成功和失败可同时出现，客户端应按 `event_id` 去重。

### `POST /api/v1/fcm/register`

手机提交 `client_id`、`device` 和 `fcm_token`。每台设备应生成并持久化独立的 `client_id`，心跳和 FCM 注册共用该 ID。相同 ID 会覆盖旧注册，同一令牌只发送一次。令牌去除首尾空白后需 20–512 个字符。返回 `ok`、`server_time`、`fcm_enabled` 和 `registered_devices`。即使 FCM 未启用也可保存注册信息。不要在反馈中附上真实请求体。

## 错误处理

鉴权失败返回 HTTP 401，PC 对连续鉴权失败的来源可能返回 429。无效输入通常返回 400，未知路由返回 404。中继队列已满时返回 503，保留已有记录。若上传快照遇到 `queue full`，PC 可先只提交两个确认数组和同步间隔，处理积压后再重试完整快照。客户端应先检查状态码，避免把错误响应当作空快照。
