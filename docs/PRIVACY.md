# 隐私与数据处理说明

Mana Moe 不做任何统计或遥测上报，以下列出额度采集、同步和通知过程中涉及的数据范围。

## 电脑端会读取什么

- **Codex**：通过标准输入输出调用官方 `codex app-server`。初始化时会调用 `account/read`，账号信息只在采样函数内部用完即弃；真正进快照的只有 `account/rateLimits/read` 返回的额度窗口、余额、重置券和到期时间。
- **Antigravity**：通过官方 `agy` CLI 的 `statusLine` 钩子从标准输入读取 JSON，过滤后只把产品名、套餐档位、积分和额度字段发给本机回环端口，不会转发邮箱或本地会话路径（也可以只在手机上手动校准）。
- **配对信息**：生成二维码时会读取电脑名和本地网卡地址。桌面二维码和复制的 v2 链接含有效期 5 分钟的一次性配对码。离线命令 `mana-moe pair --show-token`（别名 `--show`）生成的 v1 链接含完整访问令牌。请妥善保管截屏和剪贴板历史。

## 数据存在哪里

| 位置 | 保存的内容 |
| --- | --- |
| Windows 数据目录（默认 `%LOCALAPPDATA%\ManaMoe`） | `config.json`（含令牌和连接配置）、导入旧配置时的备份、`antigravity-state.json`、最近 200 条事件 `events.json`、重置雷达各来源的已读记录 `radar-seen.json` 和 `logs/` 日志 |
| Windows 当前用户设置 | 开启「开机自启」会写当前用户的 `Run` 注册表项；修复 agy 钩子会修改 `agy` 的 `settings.json` |
| Android 应用私有目录（SharedPreferences） | 服务器地址、令牌、通知偏好、缓存快照、已通知事件去重记录和可选的 FCM 注册信息（通知和桌面小组件会在屏幕上显示额度） |
| 自建中继主机 | `relay-state.json` 保存快照、公开设置、心跳、待办命令、事件和已注册推送设备；在线更换令牌时如果 `config.json` 只读，新令牌也会明文落盘在状态文件里，请妥善限制这两个文件和备份的权限（Firebase 服务账号另存） |

## 哪些请求会发到设备外部

- 手机按你的配置向电脑或中继发送带令牌的请求（局域网默认明文 HTTP），官方 CLI 也会按自身逻辑访问对应官方接口。
- 配置了 ntfy 后，推送内容可能包含额度变动信息或雷达情报。雷达消息还会发送用于跨通道去重的事件摘要 ID。手机开启直连订阅时会向你填的 ntfy 地址拉取消息。
- 启用中继后，电脑会上传快照和公开设置，并拉取手机发来的心跳和命令；启用 FCM 后，手机会把设备名、客户端 ID 和推送令牌注册到中继，由中继通过 Google FCM 推送事件。
- 在电脑端确认同步令牌时，程序会向界面显示的那个中继地址发送当前令牌和新令牌（中继令牌留空时发送本机访问令牌）。

关掉某个同步或推送通道不会自动清空已经保存的历史记录，彻底清理本地数据请看[卸载步骤](FAQ.md#怎么卸载)。反馈问题前请先去掉令牌、真实地址和个人额度；万一令牌泄露，处理步骤见[安全说明](../SECURITY.md)。

## 重置雷达会访问哪些站点

重置雷达默认关闭。只有在电脑端手动打开「启用雷达」并保存后，伴侣才会通过 HTTPS 请求以下固定站点。只关「雷达提醒」仍会刷新，关闭「启用雷达」并保存后停止所有雷达外部请求。

共 23 个固定采集地址，分布在 16 个主机上。另有一个按需核验地址 `https://publish.x.com/oembed`，只提交白名单中官方账号的公开帖子链接（`url` 含公开账号名和帖子 ID）及 `omit_script=true`，每轮最多 6 条。伴侣识别 `x.com`、`www.x.com`、`twitter.com` 和 `www.twitter.com` 的帖子链接，统一用 `https://x.com/<账号>/status/<帖子 ID>` 作为核验参数，不直接请求这些帖子页面。

| 来源 ID | 名称 | 固定采集地址 |
| --- | --- | --- |
| `home` | Codex Radar | `https://codexradar.com/` |
| `ratings` | Codex Radar 评分 | `https://codexradar.com/api/model-ratings?history=14` |
| `speed` | Agent Speed (速蹬) | `https://speed-api.codexradar.com/api/agent-speed/public/models?source=all&window=5m` |
| `geminiradar_ledger` | Gemini Radar 台账 | `https://geminiradar.com/reset-forecast/ledger.json` |
| `geminiradar_home` | Gemini Radar 资讯 | `https://geminiradar.com/` |
| `geminiradar_iq` | Gemini Radar 基准 | `https://geminiradar.com/model-iq-data.json` |
| `nextreset_codex` | NextReset.org Codex | `https://nextreset.org/api/v1/events.json` |
| `nextreset_gemini` | NextReset.net Gemini | `https://nextreset.net/api/gemini` |
| `codex_reset` | Codex Reset | `https://codex-reset.com/api/timeline` |
| `reset_tracker` | Reset Tracker | `https://reset-tracker.com/api/v1/resets.json` |
| `didcodexreset` | Did Codex Reset | `https://didcodexreset.com/openapi/v1/records?lang=zh-CN` |
| `agyreset` | Agy Reset | `https://agyreset.com/openapi/v1/records?lang=zh-CN` |
| `resetbell_codex` | ResetBell Codex | `https://resetbell.dev/api/v1/updates/changes?provider=codex&limit=30` |
| `resetbell_gemini` | ResetBell Gemini | `https://resetbell.dev/api/v1/updates/changes?provider=gemini&limit=20` |
| `antigravity_resets` | Antigravity Resets | `https://antigravity-resets.com/api/v1/resets` |
| `openai_summary` | OpenAI 状态概览 | `https://status.openai.com/api/v2/summary.json` |
| `openai_incidents` | OpenAI 官方事故 | `https://status.openai.com/api/v2/incidents.json` |
| `openai_atom` | OpenAI 事故组件流 | `https://status.openai.com/feed.atom` |
| `google_cloud_incidents` | Google Cloud 状态 | `https://status.cloud.google.com/incidents.json` |
| `google_workspace_incidents` | Google Workspace Gemini 状态 | `https://www.google.com/appsstatus/dashboard/incidents.json` |
| `antigravity_releases` | Antigravity 官方发布 | `https://antigravity.google/assets/data/releases-live.json` |
| `antigravity_blog` | Antigravity 官方博客 | `https://antigravity.google/blog/rss.xml` |
| `tokrate_speed` | Tokrate 独立测速 | `https://tokrate.dev/api/public/v1/board?window=24h` |

雷达匿名读取公开内容，不向这些站点发送你的个人额度、账号信息、Cookie、令牌或其他登录凭据。站点仍可看到请求的出口 IP 和客户端标识。伴侣不会自动访问资讯或证据中的任意链接。你在手机上点开链接时，浏览器会直接访问目标网页。
