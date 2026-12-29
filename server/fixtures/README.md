# 协议测试样例

本目录下的 JSON 为协议与规则引擎的固定测试样例和预期输出，全部使用模拟数据和固定时间戳（不含真实账号、余额或地址），供 Rust 单元测试离线校验。

调整协议字段或通知规则时，请同步检查对应样例和测试用例，避免直接用待测代码覆盖基准输出。

`radar-multisource.json` 包含 23 个固定来源的模拟输入。`radar-notification.json` 对应其中 Gemini 台账在空基线后新增的一条事件，供 Rust 核心、ntfy 请求、中继 FCM 和 Android 订阅解析共同校验。

`fcm-test-only.pem` 是公开的测试用私钥，只用于离线验证 FCM JWT 签名逻辑，切勿用于任何线上服务。
