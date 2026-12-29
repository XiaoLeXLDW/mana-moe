# Mana Moe PC 伴侣

在仓库根目录用 PowerShell 执行以下命令，工具链和临时文件都会放在项目内的 `.tools/` 目录，编译产物在 `server/target/release/mana-moe.exe`：

```powershell
./scripts/bootstrap-rust.ps1
. ./scripts/env-rust.ps1
Set-Location server
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo build --release --locked
./target/release/mana-moe.exe check
```

Windows 界面基于 WebView2，运行时请确保 `WebView2Loader.dll` 与 `mana-moe.exe` 在同一目录。前端页面（`crates/mana-moe/ui/`）直接内嵌进可执行文件，改完前端后需要重新编译；调试布局可以直接用浏览器打开 `crates/mana-moe/ui/index.html?mock=1`。

开发时也可以用模拟数据直接预览或截图（支持 `overview`、`pairing`、`server`、`rules`、`logs` 页面和 `dark` / `light` 主题，不加 `--screenshot` 会打开可交互窗口）：

```powershell
./target/release/mana-moe.exe ui-preview --page pairing --theme light --screenshot pairing.png
```

## 命令行与运行方式

- `check`：只读采样一次，打印归一化的 Codex 额度和 `agy` 检测结果。
- `pair`：首次运行会自动初始化配置，输出局域网地址和脱敏令牌。离线使用 `--show-token`（别名 `--show`）会输出含长期令牌的 v1 链接，请只在可信终端里查看。
- `run`（或直接双击 `mana-moe.exe`）：双击会打开主窗口，开机自启时走 `run` 参数默认隐藏在托盘。关掉主窗口后服务照常运行，左键点托盘图标可重新唤出，右键可配对、手动刷新、切换自启或退出。
- `setup-agy`：预览要写入的配置，`--settings-path <文件>` 可指定测试文件；钩子触发 `statusline` 时只把过滤后的字段发给本机回环地址。
  - `setup-agy --apply` 负责安装或修复钩子，如果原来有第三方 `statusLine` 钩子，确认要覆盖时需显式加 `--replace`（界面里也可以在「关于 → agy 状态栏钩子」点「修复」）。
  - 修改已有配置文件前，程序会先在同目录备份原文件为 `settings.json.mana-moe-backup-<unix-ts>`；配置已经一致时不会重复写入或备份。
- `autostart on|off|status`：管理当前用户的开机自启（注册表 `Run` 项写为 `"<exe>" run`）。使用默认数据目录启动时如果发现程序挪了位置会自动修复旧路径；显式传了 `--data-dir` 时会跳过自动修复。
- `import-python-config <旧配置路径>`：默认只预览差异，退出伴侣后加 `--apply` 才会备份并导入可信配置（如果源文件没配 `relay`，会清掉目标配置里原有的中继设置）。
- `test-push`：生成一条测试事件并按当前配置决定是否发 ntfy，伴侣正在运行时优先走本机 API。

### 配置、配对与日志

默认数据目录在 `%LOCALAPPDATA%\ManaMoe`（可用全局参数 `--data-dir <目录>` 指定），服务默认监听 `0.0.0.0:18745`，默认字段见 [default_config](crates/mana-core/src/config.rs)。局域网走明文 HTTP，请只在可信内网里用。

在「配对手机」中扫码或复制 v2 链接，手机向电脑兑换访问令牌。链接只含 5 分钟内有效的一次性配对码，不含长期令牌。配对码已用或过期时，点「刷新配对码」再试。退出伴侣或更换本机令牌后，未兑换的配对码全部失效。

远程同步请走 HTTPS 连接[云中继](crates/mana-moe-relay/README.md)，`relay` 下支持 `enabled`、`url`、`token`、`interval_seconds`。手机只存一个 Bearer 令牌，所以只有在中继已启用、地址合法且 `relay.token` 留空或与 `server.token` 一致时，配对二维码和链接才会带上远程地址。不要公开分享二维码、配对链接或 `config.json`。

- **更换令牌**：在「服务器 → 本机监听」点「重新生成」，如果云中继共用该令牌会自动同步更换，完成后手机重新扫码即可；独立中继令牌或排错见 [FAQ](../docs/FAQ.md)。
- **运行日志**：存在数据目录的 `logs/` 下，单个文件上限 1 MiB，最多保留当前日志和两份历史轮转；在「日志」页点「清空」确认即可全部清掉。

## Windows 打包

在仓库根目录执行 `./scripts/package-server.ps1`，会在 `dist/` 生成 `ManaMoe-Server-<版本>-windows-x64.zip` 和 `.sha256`。图标通过项目内 `llvm-mingw` 的 `windres` 嵌入；如果换了源图标图，可以用 `python -B scripts/branding/generate_server_icon.py` 重新生成 `.ico`（仅这一步需要 Pillow）。

## 重置雷达（Radar，默认关闭）

在「通知规则 → 重置雷达」打开「启用雷达」并保存，伴侣会从[固定的 HTTPS 来源](../docs/PRIVACY.md#重置雷达会访问哪些站点)读取 Codex 和 Antigravity / Gemini 的官方状态、发布动态与社区数据。轮询间隔默认 900 秒，最短 300 秒。每轮最多并发 4 个请求，整轮时间预算为 35 秒。

每个能产生事件的来源首次拉取成功时单独建立基线，已读指纹保存在数据目录的 `radar-seen.json`，不会补发该来源的历史消息。单个来源失败不影响其他来源更新。合并重置记录时按独立观测交叉核验，多站转载同一原帖只算一份证据。伴侣按需通过 X oEmbed 核验白名单中官方账号的公开原帖，每轮最多核对 6 条。

`radar_notifications.enabled` 和 `rules.radar_notifications_enabled` 都开启时才会推送重要更新。只关「雷达提醒」仍会刷新。关闭「启用雷达」并保存后，`radar.status` 变为 `disabled`，停止雷达对外请求。[快照](../docs/API_CONTRACT.md#重置雷达字段)中 `radar` 对象的序列化大小上限为 512 KiB。

## 自动化测试

Rust 测试全部基于[本地测试样例](fixtures/README.md)、临时目录和本机回环 mock 服务，不需要登录真实账号也不会发外部请求。更多跨平台检查见[构建说明](../docs/BUILDING.md)。
