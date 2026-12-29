# 版本说明

## Mana Moe v1.2.0

- **多源重置雷达**：不再只依赖 `codexradar.com` 一家，补齐了 Codex 与 Antigravity / Gemini 双线情报，共接入 23 个固定公开 HTTPS 来源（涵盖 `geminiradar.com`、`nextreset.org` / `nextreset.net`、`codex-reset.com`、`reset-tracker.com`、`didcodexreset.com` / `agyreset.com`、`resetbell.dev`、`antigravity-resets.com`、`tokrate.dev` 测速，以及 OpenAI、Google Cloud / Workspace 和 Antigravity 官方状态与发布动态）。
- **真实性交叉核验**：按 11 个独立运营方分组统计独立证据，多家转载同一原帖只计一次；支持按需通过 X 公开 oEmbed 匿名核对白名单官方账号原帖，并直接拒收失效或伪造帖号；明确区分预告、实际到账、重置卡与上游撤回，过滤「未重置」「倒计时」等常见误报；单源超时或异常不影响其余来源刷新与提醒，雷达快照上限 512 KiB。
- **Windows 电脑伴侣与中继**：版本号统一升至 `1.2.0`；补齐雷达开关代次锁防止关闭/重开竞态提交，统一 ntfy 雷达标题与跨通道序列 ID 去重，桌面端「通知规则 → 重置雷达」支持展开查看来源健康状态与官方服务状态，后台刷新不会覆盖未保存草稿；中继完整透传新字段，继续兼容 v1 快照与高优先级 FCM 过滤。
- **Android 客户端**：「重置雷达」页支持 Codex / Gemini·AGY 与重要度筛选，新增可展开多源健康矩阵、官方服务状态条、活跃事故卡、实时轨道卡、6 级核验徽章与双源测速/评分独立展示；修复单项额度过期时丢失最新雷达缓存、旧中继覆盖较新局域网雷达状态以及 Gemini 雷达 ntfy 误分类的问题。

## Mana Moe v1.1.1

- **配对安全升级**：PC 端二维码与配对链接改为 5 分钟内有效、单次即失效的 v2 配对码（`POST /api/v1/pairing/exchange` 按 IP 限流、响应禁缓存，更换访问令牌时旧码立即作废）；离线命令行与 Android 端仍向下兼容 v1 链接。
- **Windows 电脑伴侣**：修复 `ntfy` 主题名触发敏感词误判导致快照 500 的问题；切换中继地址时不再误发旧令牌，在线换绑支持断连恢复；全入口统一强制非回环中继 HTTPS；补齐跨进程配置锁、文件读错禁覆写、Codex Job Object 进程树清理与 ConPTY 跨块查询解析。
- **Linux 云中继（`mana-moe-relay`）**：补齐待办命令与失败事件 ACK、首空快照独立基线与多轮 FCM 持久化队列（避免批量事件截断漏推），FCM 负载改按 UTF-8 4,096 字节上限截断并支持错误码精准清理与退避重试。
- **Android 客户端**：设置页外观开关与连接草稿解耦，远端规则改字段级 PATCH 避免覆盖 PC 配置；补齐可信局域网明文守卫、独立设备 `client_id`、换绑缓存隔离、`pc_offline`/`NaN` 防护、离线校准持久化、Android 12+ 凭据备份排除与液态底栏手势取消修复。
- **打包与仓库检查**：`verify-repository.ps1` 补齐运行态文件与短令牌检查并收窄机器名匹配；服务端与中继打包改用临时目录原子替换，结束后完整还原调用终端环境变量。

## Mana Moe v1.1.0

- **Windows 电脑伴侣（Rust）**：常驻系统托盘，带浅色/深色自适应的 WebView2 界面，支持扫码配对、一键生成并在线同步云中继令牌、`agy` 状态栏钩子修复、开机自启和运行日志清理（ZIP 包内已附带 `WebView2Loader.dll`）。
- **Android 客户端（Jetpack Compose）**：支持扫码配对、局域网与云中继自动切换、2×2 与 4×2 桌面小组件，以及可选的 ntfy 推送与自配 Firebase FCM 推送。
- **Linux 云中继（`mana-moe-relay`）**：Rust 静态编译单文件，支持快照同步、在线换绑令牌、命令回传以及不依赖 OpenSSL 的 FCM HTTP v1 推送。
- **Radar 默认关闭**：手动开启后才按需拉取公开资讯、模型评分和测速数据。

[下载与校验文件](https://github.com/XiaoLeXLDW/mana-moe/releases/latest) · [使用说明](README.md#开始使用)
