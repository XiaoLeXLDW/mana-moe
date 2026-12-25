# 第三方来源

本项目原创代码和文档采用 [MIT 许可证](LICENSE)。第三方代码、数据和工具保留各自的许可与署名。分发时请保留本声明和 [许可证文本](licenses/)。

原创角色形象及其衍生图（`assets/branding/` 和应用图标）版权归作者所有，保留所有权利，不适用 MIT；如需二次使用请先联系作者。

## Android

以下组件采用 [Apache-2.0](licenses/Apache-2.0.txt)。

| 来源 | 用途 |
|---|---|
| [ZXing Android Embedded](https://github.com/journeyapps/zxing-android-embedded) 4.3.0 和 [ZXing Core](https://github.com/zxing/zxing) | 相机扫码与二维码解码 |
| [AndroidX](https://github.com/androidx/androidx) 的 Activity、Fragment、Core、WorkManager、Compose、Material 3 和 Material Icons | 界面与后台任务 |
| [miuix-blur-android](https://github.com/compose-miuix-ui/miuix) 0.9.3 | 界面模糊效果 |
| [Kotlin](https://github.com/JetBrains/kotlin) 和 [kotlinx.coroutines](https://github.com/Kotlin/kotlinx.coroutines) | 标准库与协程 |
| [Firebase Messaging](https://github.com/firebase/firebase-android-sdk) 24.1.0 | 消息推送（客户端包含 SDK，启用推送需自行配置 Firebase） |
| [Gradle Wrapper](https://github.com/gradle/gradle) 9.5.0 | 构建工具，脚本保留上游版权头 |

版本声明见 [app/build.gradle.kts](android/app/build.gradle.kts)。使用 Google Play 服务和 Firebase 服务时另有相应服务条款。

## Windows WebView2

- `webview2-com` 和 `webview2-com-sys` 0.39.1 的 [MIT 许可](licenses/webview2-rs.txt)取自[对应提交的仓库根目录](https://github.com/wravery/webview2-rs/blob/edc2caf886175ccaebe86078c9cfe1ae2a187328/LICENSE)。
- 桌面版随附的 `WebView2Loader.dll` 来自 [Microsoft.Web.WebView2 1.0.3800.47](https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.3800.47) 的 `build/native/x64`，详见 [SDK 许可](licenses/Microsoft.Web.WebView2-LICENSE.txt)和[附加声明](licenses/Microsoft.Web.WebView2-NOTICE.txt)。

## Rust

下表列出 Windows 桌面端和 Linux 中继的直接及传递运行依赖。包名链接指向对应版本的 crates.io 页面。多选许可优先采用 [Apache-2.0](licenses/Apache-2.0.txt)，其余许可和附加声明见 [Rust 依赖许可](licenses/Rust.txt)。上游署名中的邮箱以 `[at]` 表示 `@`。

在仓库根目录加载 Rust 环境后运行 `python scripts/generate-notices.py` 更新表格和许可。脚本按 [Cargo.lock](server/Cargo.lock) 调用 `cargo metadata` 读取许可，用 `cargo tree` 按目标筛选，排除开发依赖、构建依赖和过程宏。

<!-- cargo -->

| crate | 版本 | 目标 | 上游许可 |
|---|---|---|---|
| [anstream](https://crates.io/crates/anstream/1.0.1) | 1.0.1 | 桌面端、中继 | MIT OR Apache-2.0 |
| [anstyle](https://crates.io/crates/anstyle/1.0.15) | 1.0.15 | 桌面端、中继 | MIT OR Apache-2.0 |
| [anstyle-parse](https://crates.io/crates/anstyle-parse/1.0.1) | 1.0.1 | 桌面端、中继 | MIT OR Apache-2.0 |
| [anstyle-query](https://crates.io/crates/anstyle-query/1.1.6) | 1.1.6 | 桌面端、中继 | MIT OR Apache-2.0 |
| [anstyle-wincon](https://crates.io/crates/anstyle-wincon/3.0.12) | 3.0.12 | 桌面端 | MIT OR Apache-2.0 |
| [anyhow](https://crates.io/crates/anyhow/1.0.105) | 1.0.105 | 桌面端、中继 | MIT OR Apache-2.0 |
| [atomic-waker](https://crates.io/crates/atomic-waker/1.1.2) | 1.1.2 | 桌面端、中继 | Apache-2.0 OR MIT |
| [axum](https://crates.io/crates/axum/0.8.9) | 0.8.9 | 桌面端、中继 | MIT |
| [axum-core](https://crates.io/crates/axum-core/0.5.6) | 0.5.6 | 桌面端、中继 | MIT |
| [base64](https://crates.io/crates/base64/0.22.1) | 0.22.1 | 桌面端、中继 | MIT OR Apache-2.0 |
| [base64](https://crates.io/crates/base64/0.23.1) | 0.23.1 | 桌面端、中继 | MIT OR Apache-2.0 |
| [bitflags](https://crates.io/crates/bitflags/2.13.2) | 2.13.2 | 桌面端、中继 | MIT OR Apache-2.0 |
| [block-buffer](https://crates.io/crates/block-buffer/0.10.4) | 0.10.4 | 桌面端、中继 | MIT OR Apache-2.0 |
| [bytes](https://crates.io/crates/bytes/1.12.2) | 1.12.2 | 桌面端、中继 | MIT |
| [cfg-if](https://crates.io/crates/cfg-if/1.0.5) | 1.0.5 | 桌面端、中继 | MIT OR Apache-2.0 |
| [chrono](https://crates.io/crates/chrono/0.4.46) | 0.4.46 | 桌面端、中继 | MIT OR Apache-2.0 |
| [clap](https://crates.io/crates/clap/4.6.10) | 4.6.10 | 桌面端、中继 | MIT OR Apache-2.0 |
| [clap_builder](https://crates.io/crates/clap_builder/4.6.10) | 4.6.10 | 桌面端、中继 | MIT OR Apache-2.0 |
| [clap_lex](https://crates.io/crates/clap_lex/1.1.2) | 1.1.2 | 桌面端、中继 | MIT OR Apache-2.0 |
| [colorchoice](https://crates.io/crates/colorchoice/1.0.6) | 1.0.6 | 桌面端、中继 | MIT OR Apache-2.0 |
| [cookie](https://crates.io/crates/cookie/0.18.4) | 0.18.4 | 桌面端 | MIT OR Apache-2.0 |
| [cpufeatures](https://crates.io/crates/cpufeatures/0.2.17) | 0.2.17 | 桌面端、中继 | MIT OR Apache-2.0 |
| [crypto-common](https://crates.io/crates/crypto-common/0.1.7) | 0.1.7 | 桌面端、中继 | MIT OR Apache-2.0 |
| [deranged](https://crates.io/crates/deranged/0.5.9) | 0.5.9 | 桌面端 | MIT OR Apache-2.0 |
| [digest](https://crates.io/crates/digest/0.10.7) | 0.10.7 | 桌面端、中继 | MIT OR Apache-2.0 |
| [dpi](https://crates.io/crates/dpi/0.1.2) | 0.1.2 | 桌面端 | Apache-2.0 AND MIT |
| [dunce](https://crates.io/crates/dunce/1.0.5) | 1.0.5 | 桌面端 | CC0-1.0 OR MIT-0 OR Apache-2.0 |
| [equivalent](https://crates.io/crates/equivalent/1.0.3) | 1.0.3 | 桌面端、中继 | Apache-2.0 OR MIT |
| [foldhash](https://crates.io/crates/foldhash/0.2.0) | 0.2.0 | 桌面端、中继 | Zlib |
| [form_urlencoded](https://crates.io/crates/form_urlencoded/1.2.3) | 1.2.3 | 桌面端、中继 | MIT OR Apache-2.0 |
| [futures-channel](https://crates.io/crates/futures-channel/0.3.34) | 0.3.34 | 桌面端、中继 | MIT OR Apache-2.0 |
| [futures-core](https://crates.io/crates/futures-core/0.3.34) | 0.3.34 | 桌面端、中继 | MIT OR Apache-2.0 |
| [futures-task](https://crates.io/crates/futures-task/0.3.34) | 0.3.34 | 桌面端、中继 | MIT OR Apache-2.0 |
| [futures-util](https://crates.io/crates/futures-util/0.3.34) | 0.3.34 | 桌面端、中继 | MIT OR Apache-2.0 |
| [generic-array](https://crates.io/crates/generic-array/0.14.7) | 0.14.7 | 桌面端、中继 | MIT |
| [getrandom](https://crates.io/crates/getrandom/0.2.17) | 0.2.17 | 桌面端、中继 | MIT OR Apache-2.0 |
| [getrandom](https://crates.io/crates/getrandom/0.4.4) | 0.4.4 | 桌面端、中继 | MIT OR Apache-2.0 |
| [hashbrown](https://crates.io/crates/hashbrown/0.17.2) | 0.17.2 | 桌面端、中继 | MIT OR Apache-2.0 |
| [http](https://crates.io/crates/http/1.6.0) | 1.6.0 | 桌面端、中继 | MIT OR Apache-2.0 |
| [http-body](https://crates.io/crates/http-body/1.1.0) | 1.1.0 | 桌面端、中继 | MIT |
| [http-body-util](https://crates.io/crates/http-body-util/0.1.5) | 0.1.5 | 桌面端、中继 | MIT |
| [httparse](https://crates.io/crates/httparse/1.10.1) | 1.10.1 | 桌面端、中继 | MIT OR Apache-2.0 |
| [httpdate](https://crates.io/crates/httpdate/1.0.4) | 1.0.4 | 桌面端、中继 | MIT OR Apache-2.0 |
| [hyper](https://crates.io/crates/hyper/1.13.1) | 1.13.1 | 桌面端、中继 | MIT |
| [hyper-rustls](https://crates.io/crates/hyper-rustls/0.27.11) | 0.27.11 | 桌面端、中继 | Apache-2.0 OR ISC OR MIT |
| [hyper-util](https://crates.io/crates/hyper-util/0.1.22) | 0.1.22 | 桌面端、中继 | MIT |
| [iana-time-zone](https://crates.io/crates/iana-time-zone/0.1.65) | 0.1.65 | 中继 | MIT OR Apache-2.0 |
| [icu_collections](https://crates.io/crates/icu_collections/2.4.0) | 2.4.0 | 桌面端、中继 | Unicode-3.0 |
| [icu_locale_core](https://crates.io/crates/icu_locale_core/2.4.0) | 2.4.0 | 桌面端、中继 | Unicode-3.0 |
| [icu_normalizer](https://crates.io/crates/icu_normalizer/2.4.0) | 2.4.0 | 桌面端、中继 | Unicode-3.0 |
| [icu_normalizer_data](https://crates.io/crates/icu_normalizer_data/2.4.0) | 2.4.0 | 桌面端、中继 | Unicode-3.0 |
| [icu_properties](https://crates.io/crates/icu_properties/2.4.0) | 2.4.0 | 桌面端、中继 | Unicode-3.0 |
| [icu_properties_data](https://crates.io/crates/icu_properties_data/2.4.0) | 2.4.0 | 桌面端、中继 | Unicode-3.0 |
| [icu_provider](https://crates.io/crates/icu_provider/2.4.0) | 2.4.0 | 桌面端、中继 | Unicode-3.0 |
| [idna](https://crates.io/crates/idna/1.1.0) | 1.1.0 | 桌面端、中继 | MIT OR Apache-2.0 |
| [idna_adapter](https://crates.io/crates/idna_adapter/1.2.2) | 1.2.2 | 桌面端、中继 | Apache-2.0 OR MIT |
| [indexmap](https://crates.io/crates/indexmap/2.15.0) | 2.15.0 | 桌面端、中继 | Apache-2.0 OR MIT |
| [ipnet](https://crates.io/crates/ipnet/2.12.3) | 2.12.3 | 桌面端、中继 | MIT OR Apache-2.0 |
| [is_terminal_polyfill](https://crates.io/crates/is_terminal_polyfill/1.70.2) | 1.70.2 | 桌面端、中继 | MIT OR Apache-2.0 |
| [itoa](https://crates.io/crates/itoa/1.0.19) | 1.0.19 | 桌面端、中继 | MIT OR Apache-2.0 |
| [libc](https://crates.io/crates/libc/0.2.192) | 0.2.192 | 桌面端、中继 | MIT OR Apache-2.0 |
| [litemap](https://crates.io/crates/litemap/0.8.3) | 0.8.3 | 桌面端、中继 | Unicode-3.0 |
| [log](https://crates.io/crates/log/0.4.35) | 0.4.35 | 桌面端、中继 | MIT OR Apache-2.0 |
| [matchit](https://crates.io/crates/matchit/0.8.4) | 0.8.4 | 桌面端、中继 | MIT AND BSD-3-Clause |
| [memchr](https://crates.io/crates/memchr/2.8.4) | 2.8.4 | 桌面端、中继 | Unlicense OR MIT |
| [mime](https://crates.io/crates/mime/0.3.18) | 0.3.18 | 桌面端、中继 | MIT OR Apache-2.0 |
| [mio](https://crates.io/crates/mio/1.2.6) | 1.2.6 | 桌面端、中继 | MIT |
| [num-conv](https://crates.io/crates/num-conv/0.2.2) | 0.2.2 | 桌面端 | MIT OR Apache-2.0 |
| [num-traits](https://crates.io/crates/num-traits/0.2.19) | 0.2.19 | 桌面端、中继 | MIT OR Apache-2.0 |
| [once_cell](https://crates.io/crates/once_cell/1.21.4) | 1.21.4 | 桌面端、中继 | MIT OR Apache-2.0 |
| [once_cell_polyfill](https://crates.io/crates/once_cell_polyfill/1.70.2) | 1.70.2 | 桌面端 | MIT OR Apache-2.0 |
| [percent-encoding](https://crates.io/crates/percent-encoding/2.3.2) | 2.3.2 | 桌面端、中继 | MIT OR Apache-2.0 |
| [pin-project-lite](https://crates.io/crates/pin-project-lite/0.2.19) | 0.2.19 | 桌面端、中继 | Apache-2.0 OR MIT |
| [potential_utf](https://crates.io/crates/potential_utf/0.1.6) | 0.1.6 | 桌面端、中继 | Unicode-3.0 |
| [powerfmt](https://crates.io/crates/powerfmt/0.2.1) | 0.2.1 | 桌面端 | MIT OR Apache-2.0 |
| [qrcodegen](https://crates.io/crates/qrcodegen/1.8.0) | 1.8.0 | 桌面端 | MIT |
| [raw-window-handle](https://crates.io/crates/raw-window-handle/0.6.2) | 0.6.2 | 桌面端 | MIT OR Apache-2.0 OR Zlib |
| [reqwest](https://crates.io/crates/reqwest/0.12.28) | 0.12.28 | 桌面端、中继 | MIT OR Apache-2.0 |
| [ring](https://crates.io/crates/ring/0.17.14) | 0.17.14 | 桌面端、中继 | Apache-2.0 AND ISC |
| [rustls](https://crates.io/crates/rustls/0.23.49) | 0.23.49 | 桌面端、中继 | Apache-2.0 OR ISC OR MIT |
| [rustls-pki-types](https://crates.io/crates/rustls-pki-types/1.16.0) | 1.16.0 | 桌面端、中继 | MIT OR Apache-2.0 |
| [rustls-webpki](https://crates.io/crates/rustls-webpki/0.103.17) | 0.103.17 | 桌面端、中继 | ISC |
| [ryu](https://crates.io/crates/ryu/1.0.23) | 1.0.23 | 桌面端、中继 | Apache-2.0 OR BSL-1.0 |
| [serde](https://crates.io/crates/serde/1.0.230) | 1.0.230 | 桌面端、中继 | MIT OR Apache-2.0 |
| [serde_core](https://crates.io/crates/serde_core/1.0.230) | 1.0.230 | 桌面端、中继 | MIT OR Apache-2.0 |
| [serde_json](https://crates.io/crates/serde_json/1.0.157) | 1.0.157 | 桌面端、中继 | MIT OR Apache-2.0 |
| [serde_path_to_error](https://crates.io/crates/serde_path_to_error/0.1.20) | 0.1.20 | 桌面端、中继 | MIT OR Apache-2.0 |
| [serde_urlencoded](https://crates.io/crates/serde_urlencoded/0.7.1) | 0.7.1 | 桌面端、中继 | MIT/Apache-2.0 |
| [sha2](https://crates.io/crates/sha2/0.10.9) | 0.10.9 | 桌面端、中继 | MIT OR Apache-2.0 |
| [slab](https://crates.io/crates/slab/0.4.12) | 0.4.12 | 桌面端、中继 | MIT |
| [smallvec](https://crates.io/crates/smallvec/1.16.7) | 1.16.7 | 桌面端、中继 | MIT OR Apache-2.0 |
| [socket2](https://crates.io/crates/socket2/0.6.7) | 0.6.7 | 桌面端、中继 | MIT OR Apache-2.0 |
| [stable_deref_trait](https://crates.io/crates/stable_deref_trait/1.2.1) | 1.2.1 | 桌面端、中继 | MIT OR Apache-2.0 |
| [strsim](https://crates.io/crates/strsim/0.11.1) | 0.11.1 | 桌面端、中继 | MIT |
| [subtle](https://crates.io/crates/subtle/2.6.1) | 2.6.1 | 桌面端、中继 | BSD-3-Clause |
| [sync_wrapper](https://crates.io/crates/sync_wrapper/1.0.3) | 1.0.3 | 桌面端、中继 | Apache-2.0 |
| [thiserror](https://crates.io/crates/thiserror/2.0.21) | 2.0.21 | 桌面端 | MIT OR Apache-2.0 |
| [time](https://crates.io/crates/time/0.3.55) | 0.3.55 | 桌面端 | MIT OR Apache-2.0 |
| [time-core](https://crates.io/crates/time-core/0.1.9) | 0.1.9 | 桌面端 | MIT OR Apache-2.0 |
| [tinystr](https://crates.io/crates/tinystr/0.8.5) | 0.8.5 | 桌面端、中继 | Unicode-3.0 |
| [tokio](https://crates.io/crates/tokio/1.55.0) | 1.55.0 | 桌面端、中继 | MIT |
| [tokio-rustls](https://crates.io/crates/tokio-rustls/0.26.6) | 0.26.6 | 桌面端、中继 | MIT OR Apache-2.0 |
| [tower](https://crates.io/crates/tower/0.5.3) | 0.5.3 | 桌面端、中继 | MIT |
| [tower-http](https://crates.io/crates/tower-http/0.6.11) | 0.6.11 | 桌面端、中继 | MIT |
| [tower-layer](https://crates.io/crates/tower-layer/0.3.3) | 0.3.3 | 桌面端、中继 | MIT |
| [tower-service](https://crates.io/crates/tower-service/0.3.3) | 0.3.3 | 桌面端、中继 | MIT |
| [tracing](https://crates.io/crates/tracing/0.1.45) | 0.1.45 | 桌面端、中继 | MIT |
| [tracing-core](https://crates.io/crates/tracing-core/0.1.37) | 0.1.37 | 桌面端、中继 | MIT |
| [try-lock](https://crates.io/crates/try-lock/0.2.5) | 0.2.5 | 桌面端、中继 | MIT |
| [typenum](https://crates.io/crates/typenum/1.20.1) | 1.20.1 | 桌面端、中继 | MIT OR Apache-2.0 |
| [untrusted](https://crates.io/crates/untrusted/0.9.0) | 0.9.0 | 桌面端、中继 | ISC |
| [url](https://crates.io/crates/url/2.5.9) | 2.5.9 | 桌面端、中继 | MIT OR Apache-2.0 |
| [utf8_iter](https://crates.io/crates/utf8_iter/1.1.0) | 1.1.0 | 桌面端、中继 | Apache-2.0 OR MIT |
| [utf8parse](https://crates.io/crates/utf8parse/0.2.2) | 0.2.2 | 桌面端、中继 | Apache-2.0 OR MIT |
| [utf_types](https://crates.io/crates/utf_types/1.0.0) | 1.0.0 | 桌面端、中继 | Apache-2.0 OR MIT |
| [want](https://crates.io/crates/want/0.3.2) | 0.3.2 | 桌面端、中继 | MIT |
| [webpki-roots](https://crates.io/crates/webpki-roots/1.0.12) | 1.0.12 | 桌面端、中继 | CDLA-Permissive-2.0 |
| [webview2-com](https://crates.io/crates/webview2-com/0.39.1) | 0.39.1 | 桌面端 | MIT |
| [webview2-com-sys](https://crates.io/crates/webview2-com-sys/0.39.1) | 0.39.1 | 桌面端 | MIT |
| [windows](https://crates.io/crates/windows/0.62.2) | 0.62.2 | 桌面端 | MIT OR Apache-2.0 |
| [windows-collections](https://crates.io/crates/windows-collections/0.3.2) | 0.3.2 | 桌面端 | MIT OR Apache-2.0 |
| [windows-core](https://crates.io/crates/windows-core/0.62.2) | 0.62.2 | 桌面端 | MIT OR Apache-2.0 |
| [windows-future](https://crates.io/crates/windows-future/0.3.2) | 0.3.2 | 桌面端 | MIT OR Apache-2.0 |
| [windows-link](https://crates.io/crates/windows-link/0.101.0) | 0.101.0 | 桌面端 | MIT OR Apache-2.0 |
| [windows-link](https://crates.io/crates/windows-link/0.2.1) | 0.2.1 | 桌面端 | MIT OR Apache-2.0 |
| [windows-numerics](https://crates.io/crates/windows-numerics/0.3.1) | 0.3.1 | 桌面端 | MIT OR Apache-2.0 |
| [windows-result](https://crates.io/crates/windows-result/0.4.1) | 0.4.1 | 桌面端 | MIT OR Apache-2.0 |
| [windows-strings](https://crates.io/crates/windows-strings/0.5.1) | 0.5.1 | 桌面端 | MIT OR Apache-2.0 |
| [windows-sys](https://crates.io/crates/windows-sys/0.101.0) | 0.101.0 | 桌面端 | MIT OR Apache-2.0 |
| [windows-sys](https://crates.io/crates/windows-sys/0.61.2) | 0.61.2 | 桌面端 | MIT OR Apache-2.0 |
| [windows-threading](https://crates.io/crates/windows-threading/0.2.1) | 0.2.1 | 桌面端 | MIT OR Apache-2.0 |
| [windows-version](https://crates.io/crates/windows-version/0.1.7) | 0.1.7 | 桌面端 | MIT OR Apache-2.0 |
| [writeable](https://crates.io/crates/writeable/0.6.4) | 0.6.4 | 桌面端、中继 | Unicode-3.0 |
| [wry](https://crates.io/crates/wry/0.58.2) | 0.58.2 | 桌面端 | Apache-2.0 OR MIT |
| [yoke](https://crates.io/crates/yoke/0.8.4) | 0.8.4 | 桌面端、中继 | Unicode-3.0 |
| [zerofrom](https://crates.io/crates/zerofrom/0.1.8) | 0.1.8 | 桌面端、中继 | Unicode-3.0 |
| [zeroize](https://crates.io/crates/zeroize/1.9.2) | 1.9.2 | 桌面端、中继 | Apache-2.0 OR MIT |
| [zerotrie](https://crates.io/crates/zerotrie/0.2.5) | 0.2.5 | 桌面端、中继 | Unicode-3.0 |
| [zerovec](https://crates.io/crates/zerovec/0.11.9) | 0.11.9 | 桌面端、中继 | Unicode-3.0 |
| [zmij](https://crates.io/crates/zmij/1.0.23) | 1.0.23 | 桌面端、中继 | MIT |
