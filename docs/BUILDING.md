# 构建与发布检查

以下命令均在仓库根目录执行。当前版本为 **1.1.0**（Android 包名 `moe.mana.app`，`versionCode` 113），首次构建需要联网。

## Windows PC 伴侣

需要 x64 Windows、PowerShell、Git 和系统自带的 `curl.exe`。引导脚本会把 Rust 1.100.1（`gnullvm`）、`rustfmt`、`Clippy` 和 `llvm-mingw` 下载到 `.tools/` 里，新开终端记得先重新加载环境脚本。

```powershell
.\scripts\bootstrap-rust.ps1
. .\scripts\env-rust.ps1
Push-Location server
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo build --release --locked -p mana-moe
Pop-Location
.\scripts\package-server.ps1
```

编译出的可执行文件位于 `server/target/release/`（图标由 `windres` 自动嵌入）。打包脚本会自动读取 Cargo 版本号，在 `dist/` 下生成 `ManaMoe-Server-1.1.0-windows-x64.zip` 和 `.sha256` 校验文件。命令行参数见 [PC 伴侣说明](../server/README.md)。

## Linux 中继

在 Windows 上可以直接用项目里的 Clang 和 `rust-lld` 交叉检查或直接打出静态二进制（首次需安装目标标准库）：

```powershell
. .\scripts\env-rust.ps1
Push-Location server
rustup target add x86_64-unknown-linux-musl
cargo check --locked -p mana-moe-relay --target x86_64-unknown-linux-musl
Pop-Location
.\scripts\package-relay.ps1
```

在 x86_64 Linux 上编译静态二进制，先装好 `rustup`、C 编译器和 musl 工具链（Ubuntu 装 `build-essential` 和 `musl-tools`），然后在 `server/` 目录下执行，让 `rustup` 自动匹配 `rust-toolchain.toml`：

```sh
cd server
rustup target add x86_64-unknown-linux-musl
cargo test --locked -p mana-core -p mana-moe-relay
cargo build --locked --release -p mana-moe-relay --target x86_64-unknown-linux-musl
```

产物在 `target/x86_64-unknown-linux-musl/release/mana-moe-relay`，部署方式见[中继说明](../server/crates/mana-moe-relay/README.md)。

## Android

工具链版本：JDK 17、Gradle Wrapper 9.5.0、Android Gradle Plugin 9.3.2、Kotlin 2.4.10，Android SDK Platform 37.0 / Build Tools 37.0.0（`minSdk 26`，`targetSdk 36`）。

```powershell
.\android\build.ps1 -Unsigned
```

脚本会自动调用 `android/scripts/bootstrap.ps1` 在项目内准备好 JDK 和 SDK，跑完 Debug 单测、Debug/Release 的 Lint 和构建，并校验 16 KiB 页对齐；依赖缓存好之后可以加 `-Offline`。开发调试直接装 `android/app/build/outputs/apk/debug/app-debug.apk`，未签名的 `android/build/dist/ManaMoe-1.1.0-unsigned.apk` 不能直接安装。

Linux 下配好 `JAVA_HOME` 和 `ANDROID_HOME` 后，直接跑和 CI 一样的命令即可：

```sh
cd android
./gradlew --no-daemon testDebugUnitTest lintDebug assembleDebug assembleRelease
```

### Firebase 与签名

- 仓库默认不包含 `android/app/google-services.json`，公开版默认关闭 FCM。要自建 FCM 推送的话，在自己的 Firebase 项目里注册相同包名，把客户端配置文件放到该路径后重新构建；对应的服务账号 JSON 只放在中继服务器上。
- 如果本地放了 `android/app/google-services.json`，打公开包时加上 `-PublicRelease`（`.\android\build.ps1 -PublicRelease`），脚本会自动跳过 Firebase 配置并校验 APK 资源里没有混入个人 Firebase 字段。
- Windows 本地签名默认读取 `android/.signing/mana-moe-local.jks`（别名 `manamoe`，密钥库与密钥密码相同）及同目录的 DPAPI 密文密码 `mana-moe-local.pass.dpapi`（在同一 Windows 账号下通过 `Read-Host -AsSecureString | ConvertFrom-SecureString` 生成）。
- 两个文件都就绪后运行 `.\android\build.ps1`，会自动完成对齐、签名和证书校验，输出 `android/build/dist/ManaMoe-1.1.0.apk` 和 `.sha256`；缺少签名文件或传了 `-Unsigned` 则只生成未签名包。发更新版时注意核对签名证书指纹与上一版一致。

## CI 与发版核对

GitHub Actions 里的两个工作流都会先跑仓库检查：服务端工作流负责测试并打包 Windows 伴侣和 Linux 静态中继，Android 工作流在无 Firebase 配置下跑单测、Lint 并输出 Debug 与未签名 Release APK。CI 不保存签名密钥，也不自动发版。

发版前自己按顺序过一遍：
1. 核对 Cargo 版本、Android 版本、`CHANGELOG.md` 和待打标签（如 `v1.1.0`），暂存改动后跑通 `.\scripts\verify-repository.ps1` 并确认 CI 全绿。
2. 拿一个干净目录解压 Windows ZIP，实测图标、托盘、扫码配对、同步和退出；真机实测 APK 安装/覆盖升级、通知和小组件。
3. 确认发行包里没有夹带个人配置或密钥，用 `Get-FileHash -Algorithm SHA256 文件名` 核对每个产物和对应的 `.sha256`（中继二进制同理）。
4. 把验好的产物和校验文件上传到 GitHub Releases，构建产物本身不要提交进源码仓库。
