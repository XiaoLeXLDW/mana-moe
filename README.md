<p align="center">
  <img src="assets/branding/readme-icon.png" width="112" height="112" alt="蓝条娘 App 图标">
</p>

# Mana Moe · 蓝条娘

在 Android 手机上查看电脑端的 Codex 和 Antigravity 额度，接收余量与重置提醒。

[下载正式版](https://github.com/XiaoLeXLDW/mana-moe/releases/latest) ·
[问题反馈](https://github.com/XiaoLeXLDW/mana-moe/issues) ·
[自动构建](https://github.com/XiaoLeXLDW/mana-moe/actions)

本项目与 OpenAI、Google 无隶属关系。

## 开始使用

1. 从 [GitHub Releases](https://github.com/XiaoLeXLDW/mana-moe/releases/latest) 下载 `ManaMoe-<版本>.apk`、`ManaMoe-Server-<版本>-windows-x64.zip` 以及对应的 `.sha256` 文件，在 PowerShell 里用 `Get-FileHash 文件名 -Algorithm SHA256` 核对无误后安装 APK。
2. 把 ZIP 完整解压到一个固定目录，保留同目录下的 `WebView2Loader.dll`，双击 `mana-moe.exe` 启动。如果 Windows 防火墙弹窗，只勾选允许专用网络即可。
3. 确保手机和电脑在同一个可信局域网下，在主窗口左侧点「配对手机」（或右键托盘图标选「显示配对二维码」），用手机 App 的「扫码配对」扫一下，核对电脑名和地址后确认。
4. 如果还要看 Antigravity 额度，在「关于」里点一下 `agy` 状态栏钩子的「修复」；想开机自动在后台跑，把「开机自启」打开就行。

**配对二维码和链接包含 5 分钟内有效的一次性配对码，不要截屏发给别人。** 关掉主窗口后，程序会继续留在托盘里运行。

## 适用范围

- 电脑伴侣支持 Windows x64，手机需要 Android 8.0 及以上，使用前请先在电脑上登录对应的官方工具。Codex 额度通过官方 `codex app-server` 读取，Antigravity 额度通过官方 `agy` CLI 的 `statusLine` 钩子同步。
- 默认监听 `0.0.0.0:18745`，局域网走明文 HTTP + Bearer 令牌，请只在自己信任的局域网里用；外网远程查看建议配 Tailscale、WireGuard，或者部署[自建 HTTPS 中继](server/crates/mana-moe-relay/README.md)。
- 公开版支持局域网同步、手机本地通知和可选的 ntfy；如果要用 Google FCM 推送，需要用自己的 Firebase 项目自行构建 APK 并配合中继使用。
- [重置雷达](docs/FAQ.md#重置雷达怎么看)默认关闭。手动开启后，电脑会汇总 Codex 和 Antigravity / Gemini 的官方服务状态、发布动态，以及多个社区站点的重置记录、模型评分和测速数据。雷达请求不携带个人额度或账号信息。

## 从源码构建

在仓库根目录用 PowerShell 执行（首次构建会自动联网拉取项目内工具链和依赖）：

```powershell
.\scripts\bootstrap-rust.ps1
.\scripts\package-server.ps1
.\android\build.ps1 -Unsigned
```

未签名的 Release APK 无法直接安装，日常开发测试可以装 Debug APK；CI 不保存发布密钥，也不会自动发版。

## 项目导航

| 内容 | 入口 |
| --- | --- |
| 配对、通知、卸载与故障排查 | [FAQ](docs/FAQ.md) · [PC 伴侣](server/README.md) |
| 构建、签名与发布检查 | [BUILDING](docs/BUILDING.md) |
| 配对协议、接口与中继 | [API](docs/API_CONTRACT.md) · [中继部署](server/crates/mana-moe-relay/README.md) |
| 数据处理与安全报告 | [PRIVACY](docs/PRIVACY.md) · [SECURITY](SECURITY.md) |
| 参与贡献与版本说明 | [CONTRIBUTING](CONTRIBUTING.md) · [CHANGELOG](CHANGELOG.md) |

## 许可证与致谢

原创代码和文档采用 [MIT](LICENSE)。原创角色形象及其衍生图（`assets/branding/` 和应用图标）版权归作者所有，保留所有权利，不适用 MIT；如需二次使用请先联系作者。感谢 [ZXing](https://github.com/zxing/zxing)、[ntfy](https://github.com/binwiederhier/ntfy) 和各上游项目。依赖与派生代码保留各自许可证，详见[第三方声明](THIRD_PARTY_NOTICES.md)。
