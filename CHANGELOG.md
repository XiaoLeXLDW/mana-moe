# 版本说明

## Mana Moe v1.1.0

- **Windows 电脑伴侣（Rust）**：常驻系统托盘，带浅色/深色自适应的 WebView2 界面，支持扫码配对、一键生成并在线同步云中继令牌、`agy` 状态栏钩子修复、开机自启和运行日志清理（ZIP 包内已附带 `WebView2Loader.dll`）。
- **Android 客户端（Jetpack Compose）**：支持扫码配对、局域网与云中继自动切换、2×2 与 4×2 桌面小组件，以及可选的 ntfy 推送与自配 Firebase FCM 推送。
- **Linux 云中继（`mana-moe-relay`）**：Rust 静态编译单文件，支持快照同步、在线换绑令牌、命令回传以及不依赖 OpenSSL 的 FCM HTTP v1 推送。
- **Radar 默认关闭**：手动开启后才按需拉取公开资讯、模型评分和测速数据。

[下载与校验文件](https://github.com/XiaoLeXLDW/mana-moe/releases/latest) · [使用说明](README.md#开始使用)
