# Mana Moe 云中继

电脑伴侣会定时把最新快照和公开设置上传到中继，手机在外面通过同一个 HTTPS 地址直接读取；手机端改的通知规则、手动校准或测试推送请求，也会在电脑下一次同步时带回执行。

## Linux 部署

在 x86_64 Linux 上装好 `rustup` 和 musl 工具链（Ubuntu 装 `musl-tools`），切到 `server/` 目录编译静态二进制（`rustup` 会自动按 `rust-toolchain.toml` 匹配版本）：

```sh
cargo --version
rustup target add x86_64-unknown-linux-musl
cargo build --locked --release -p mana-moe-relay --target x86_64-unknown-linux-musl
sudo install -m 0755 target/x86_64-unknown-linux-musl/release/mana-moe-relay /usr/local/bin/mana-moe-relay
```

建议建一个无登录权限的系统用户和同名组 `mana-relay`，把配置存到 `/etc/mana-moe-relay/config.json`，把下面的 `<PC_ACCESS_TOKEN>` 换成电脑伴侣里的「访问令牌」。配置和 Firebase 服务账号建议归 `root:mana-relay` 所有，权限设成 `0640`：

```json
{
  "host": "127.0.0.1",
  "port": 18745,
  "token": "<PC_ACCESS_TOKEN>",
  "state_dir": "/var/lib/mana-moe-relay",
  "fcm_service_account": "/etc/mana-moe-relay/firebase-sa.json"
}
```

如果要开启 FCM 推送，先在 Firebase 项目里启用 FCM HTTP v1 API，再把带发送权限的服务账号 JSON（包含 `project_id`、`client_email` 和 PKCS#8 格式 `private_key`）放到上面配置的路径即可。中继直接在内存里签发 RS256 JWT 并缓存访问令牌，不需要装 OpenSSL 命令行工具；不放服务账号也能照常同步快照，只是关掉 FCM。注意千万不要把配置、服务账号或状态文件提交进仓库。

把下面的 systemd 单元保存为 `/etc/systemd/system/mana-moe-relay.service`（systemd 会自动创建状态目录）：

```ini
[Unit]
Description=Mana Moe Cloud Relay
After=network-online.target
Wants=network-online.target

[Service]
User=mana-relay
Group=mana-relay
StateDirectory=mana-moe-relay
StateDirectoryMode=0700
UMask=0077
ExecStart=/usr/local/bin/mana-moe-relay --config /etc/mana-moe-relay/config.json
Restart=on-failure
RestartSec=5
NoNewPrivileges=true
PrivateTmp=true

[Install]
WantedBy=multi-user.target
```

```sh
sudo systemctl daemon-reload
sudo systemctl enable --now mana-moe-relay.service
curl -fsS http://127.0.0.1:18745/api/v1/health
```

在已经配好 HTTPS 证书的 Nginx 站点里加上反代规则，只对外暴露 HTTPS，保留 `Authorization` 头并关闭缓存。`/api/v1/health` 无需鉴权，会返回电脑在线状态和已注册 FCM 设备数，有需要可以在 Nginx 里限制访问来源：

```nginx
location /api/v1/ {
    client_max_body_size 2m;
    proxy_pass http://127.0.0.1:18745;
    proxy_set_header Authorization $http_authorization;
    proxy_cache off;
}
```

最后到电脑端「服务器 → 云中继」打开开关，填入 HTTPS 根地址并把令牌留空，点「保存并应用」即可（客户端会自动拼 `/api/v1/…`）。健康检查的在线窗口默认为 90 秒。电脑上报同步间隔时，窗口为该间隔的 3 倍，最短 90 秒。

## 在线更换令牌

因为手机端只保存一个 Bearer 令牌，最省心的用法是电脑端把「云中继 → 令牌」留空，让中继直接共用本机「访问令牌」：扫码一次就能同时配好局域网和远程地址；以后想换令牌，在「服务器 → 本机监听」点「重新生成」确认，伴侣会自动帮中继换绑再切本机，最后手机重新扫码即可。

如果你只打算让手机连云中继（不用局域网），也可以用独立令牌：先在电脑端「云中继 → 令牌」填好中继当前令牌并保存，换绑时点旁边的钥匙图标生成新令牌，核对地址后点「同步令牌到中继」，手机端手动填入远程地址和新令牌并把局域网地址留空。

收到换绑请求后，中继会优先把新令牌写回 `config.json`；如果因为配置只读（比如 `0640`）写不进去，会把新令牌和原配置令牌的 SHA-256 摘要存到状态文件的 `auth_override` 字段里。重启时只有原配置令牌没变才会继续沿用它；如果管理员手动改了 `config.json` 并重启，新配置会自动生效、旧的覆盖项会被清掉。

## 状态文件与备份

中继状态保存在 `<state_dir>/relay-state.json`（上例为 `/var/lib/mana-moe-relay/relay-state.json`），采用 UTF-8 JSON，时间戳为 Unix 秒。如果配置里省略了 `state_dir` 或 `fcm_service_account`，会默认找配置文件同目录下的 `runtime/` 和 `firebase-sa.json`；写相对路径时会按进程工作目录解析，建议直接写绝对路径。

状态目录和文件建议保持服务用户独占（目录 `0700`、文件 `0600`），且同一目录不要同时跑两个中继进程。备份时建议先停服务，把配置、状态文件和服务账号一起打包并限制权限；恢复旧备份可能会把已换掉的令牌还原回去，也会丢失备份之后的新设备注册和待办命令。

| 字段 | 说明 |
| --- | --- |
| `snapshot`、`settings`、`pc_last_push_at`、`sync_interval_secs` | 最近一份快照、公开设置、电脑最后同步时间和上报的同步间隔 |
| `pending_commands`、`client_heartbeats`、`extra_events` | 最多 50 条带稳定 ID 的命令（合计最多 3 MiB）、最近一天内最多 128 个客户端的心跳、最近 50 条中继事件 |
| `fcm_tokens` | 按客户端 ID 索引的推送令牌，最多 64 条，超过 90 天未更新的注册在写入时清理 |
| `fcm_baseline_initialized`、`fcm_pending_events` | 首份快照是否已建立基线、最多 200 条待发送事件。每轮最多发送 5 条，发送结果落盘后出队 |
| `fcm_pushed_event_ids`、`fcm_failed_event_ids` | 最近 200 条已推去重 ID，以及最多 50 条待回传电脑端走 ntfy 补发的失败 ID |
