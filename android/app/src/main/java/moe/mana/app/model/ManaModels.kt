package moe.mana.app.model

import org.json.JSONArray
import org.json.JSONObject
import org.json.JSONTokener
import java.util.UUID

enum class NtfyMode(val wireValue: String, val labelZh: String, val descZh: String) {
    ALWAYS("always", "始终双发", "主通道与 ntfy 同时推送，最稳"),
    FALLBACK("fallback", "FCM 失败兜底", "Google FCM 失败或云中继失联时自动走 ntfy 补发"),
    OFF("off", "关闭", "仅通过伴侣 API / FCM 同步，不发 ntfy");

    companion object {
        fun fromWire(raw: String?): NtfyMode =
            entries.firstOrNull { it.wireValue.equals(raw, ignoreCase = true) } ?: OFF
    }
}

enum class QuotaSeverity { HEALTHY, WARNING, CRITICAL }

data class DaemonHealth(
    val status: String = "offline",
    val stale: Boolean = true,
    val pollLatencySeconds: Double? = null,
    val lastCodexSampleAt: Long? = null,
    val lastAntigravitySampleAt: Long? = null,
    val ntfyMode: NtfyMode = NtfyMode.OFF,
    val ntfyEnabled: Boolean = false,
    val ntfyLastDeliveryAt: Long? = null,
    val ntfyLastError: String? = null,
)

data class QuotaWindow(
    val id: String,
    val provider: String,
    val group: String,
    val label: String,
    val windowLabel: String,
    val durationMinutes: Double,
    val remainingPercent: Double,
    val resetsAt: Long?,
    val resetStatus: String,
    val source: String,
    val observedAt: Long?,
    val stale: Boolean,
    val muted: Boolean,
    val pinned: Boolean,
) {
    val severity: QuotaSeverity
        get() = when {
            remainingPercent <= 5.0 -> QuotaSeverity.CRITICAL
            remainingPercent <= 20.0 -> QuotaSeverity.WARNING
            else -> QuotaSeverity.HEALTHY
        }

    fun sourceDisplayZh(): String = when (source) {
        "codex_rpc" -> "Codex 实时"
        "antigravity_statusline" -> "CLI 同步"
        "manual" -> "手动校准"
        "demo" -> "示例预览"
        else -> source
    }
}

data class CodexCreditsBalance(
    val status: String = "unavailable",
    val hasCredits: Boolean = false,
    val unlimited: Boolean = false,
    val balance: Double? = null,
    val planType: String? = null,
    val observedAt: Long? = null,
) {
    fun formatShortZh(): String = when {
        unlimited -> "无限"
        balance != null -> String.format(java.util.Locale.US, "%,.0f", balance)
        else -> "--"
    }

    fun formatExactZh(): String = when {
        unlimited -> "无限额度"
        balance != null -> String.format(java.util.Locale.US, "%,.0f 点", balance)
        else -> "待同步"
    }
}

data class ResetCreditItem(
    val id: String,
    val expiresAt: Long?,
    val label: String,
)

data class CodexResetCredits(
    val status: String = "unavailable",
    val availableCount: Int = 0,
    val unknownExpiryCount: Int = 0,
    val items: List<ResetCreditItem> = emptyList(),
)

data class AntigravityAiCredits(
    val status: String = "unavailable",
    val remainingAmount: Double? = null,
    val planTier: String? = null,
    val useG1Credits: Boolean? = null,
    val observedAt: Long? = null,
)

data class CreditsSummary(
    val codexCredits: CodexCreditsBalance = CodexCreditsBalance(),
    val codexResetCredits: CodexResetCredits = CodexResetCredits(),
    val antigravityAiCredits: AntigravityAiCredits = AntigravityAiCredits(),
)

data class RadarSourceState(
    val name: String,
    val status: String,
    val lastSuccessAt: Long?,
    val lastError: String?,
)

data class RadarLedgerItem(
    val title: String,
    val date: String,
    val detail: String,
    val url: String,
    val importance: String = "high",
) {
    val isHighImportance: Boolean get() = importance.equals("high", ignoreCase = true)
}

data class RadarNewsItem(
    val title: String,
    val publishedAt: String,
    val summary: String,
    val url: String,
    val importance: String = "normal",
) {
    val isHighImportance: Boolean get() = importance.equals("high", ignoreCase = true)
}

data class RadarRatingItem(
    val model: String,
    val score: Double,
    val sampleCount: Int,
)

data class RadarSpeedItem(
    val model: String,
    val tokensPerSecond: Double,
    val window: String,
)

data class RadarSnapshot(
    val status: String = "unavailable",
    val updatedAt: Long? = null,
    val sources: List<RadarSourceState> = emptyList(),
    val resetLedger: List<RadarLedgerItem> = emptyList(),
    val news: List<RadarNewsItem> = emptyList(),
    val ratings: List<RadarRatingItem> = emptyList(),
    val speed: List<RadarSpeedItem> = emptyList(),
)

data class ManaEvent(
    val eventId: String,
    val provider: String,
    val kind: String,
    val priority: Int,
    val title: String,
    val message: String,
    val createdAt: Long,
    val deliveredNtfy: Boolean,
)

internal fun normalizedEventId(id: String?): String? =
    id?.trim()?.takeIf { it.isNotEmpty() && it != "null" && it.none { char -> char.isISOControl() } }

data class ManaSnapshot(
    val schemaVersion: Int = 1,
    val generatedAt: Long = 0L,
    val daemon: DaemonHealth = DaemonHealth(),
    val quotas: List<QuotaWindow> = emptyList(),
    val credits: CreditsSummary = CreditsSummary(),
    val radar: RadarSnapshot = RadarSnapshot(),
    val recentEvents: List<ManaEvent> = emptyList(),
    val isDemo: Boolean = false,
) {
    val isOffline: Boolean
        get() = daemon.stale || daemon.status == "pc_offline" || daemon.status == "waiting_for_pc" ||
            daemon.status == "offline"
}

data class QuietHoursConfig(
    val enabled: Boolean = false,
    val start: String = "01:00",
    val end: String = "08:00",
)

data class DaemonSettings(
    val ntfyMode: NtfyMode = NtfyMode.OFF,
    val ntfyTopicConfigured: Boolean = false,
    val fallbackTimeoutSeconds: Int = 180,
    val quotaDropStepPercent: Double = 3.0,
    val lowQuotaThresholdPercent: Double = 20.0,
    val lowQuotaDropStepPercent: Double = 1.0,
    val shortWindowDropStepPercent: Double = 10.0,
    val shortWindowLowDropStepPercent: Double = 5.0,
    val resetNotificationsEnabled: Boolean = true,
    val resetTimeNotificationsEnabled: Boolean = true,
    val creditExpiryNotificationsEnabled: Boolean = true,
    val radarNotificationsEnabled: Boolean = true,
    val excludedWindows: List<String> = listOf("codex_bengalfox:primary:300"),
    val quietHours: QuietHoursConfig = QuietHoursConfig(),
)

data class LocalAppConfig(
    val primaryBaseUrl: String = "",
    val lanBaseUrl: String = "",
    val bearerToken: String = "",
    val ntfyTopicUrl: String = "",
    val ntfyToken: String = "",
    val ntfyFallbackPollEnabled: Boolean = true,
    val foregroundPollSeconds: Int = 5,
    val backgroundSyncMinutes: Int = 15,
    val followSystemTheme: Boolean = true,
    val forceDarkTheme: Boolean = true,
    val liquidGlassEnabled: Boolean = true,
    val localNotificationsEnabled: Boolean = true,
    val pairingRevision: Long = 0L,
    val allowCleartextLan: Boolean = false,
) {
    fun hasCompanionServer(): Boolean = primaryBaseUrl.isNotBlank() || lanBaseUrl.isNotBlank()
    fun hasNtfyDirect(): Boolean = ntfyFallbackPollEnabled && ntfyTopicUrl.isNotBlank()
    fun hasAnySyncTarget(): Boolean = hasCompanionServer() || hasNtfyDirect()

    override fun toString() = "LocalAppConfig(pairingRevision=$pairingRevision)"
}

data class ManualCalibrationRequest(
    val bucketId: String,
    val label: String,
    val group: String,
    val durationMinutes: Int,
    val remainingPercent: Double,
    val resetsAtEpochSeconds: Long?,
    val planTier: String? = null,
    val aiCreditsRemaining: Double? = null,
    val useG1Credits: Boolean? = null,
)

object ManaJson {
    private val highRadarZh = listOf(
        "全量重置", "额度重置", "重置额度", "重置券", "重置卡", "发卡",
        "补偿", "赠送额度", "翻倍", "额度调整", "降额", "限流", "限额",
        "故障", "中断", "宕机", "不可用", "服务异常", "错误率", "大规模报错",
        "通报", "封禁", "封号", "停服", "维护公告",
    )
    private val highRadarEn = listOf(
        "outage", "incident", "major disruption", "service disruption",
        "elevated error", "degraded performance", "rate limit",
        "quota reset", "usage reset", "reset credit", "bonus credit",
        "double quota", "ban wave", "downtime",
    )

    fun classifyRadarNewsImportance(title: String, summary: String): String {
        val text = "$title $summary"
        if (highRadarZh.any { text.contains(it) }) return "high"
        val lower = text.lowercase()
        if (highRadarEn.any { lower.contains(it) }) return "high"
        return "normal"
    }

    private fun JSONObject.optLongOrNull(key: String): Long? = opt(key)?.toString()?.toLongOrNull()

    private fun JSONObject.optDoubleOrNull(key: String): Double? =
        optDouble(key).takeIf { it.isFinite() }

    private fun JSONObject.optBoolOrNull(key: String): Boolean? =
        if (has(key) && !isNull(key)) optBoolean(key) else null

    private fun JSONObject.optStringOrNull(key: String): String? =
        if (has(key) && !isNull(key)) optString(key).takeIf { it.isNotEmpty() } else null

    // Reserve all wire IDs first, including any real IDs that look like generated suffixes.
    private fun JSONArray.uniqueIds(prefix: String): List<String> {
        val originals = List(length()) { i ->
            (optJSONObject(i)?.opt("id") as? String)?.takeIf { it.isNotBlank() }
        }
        val reserved = originals.toSet()
        val used = mutableSetOf<String>()
        val nextSuffix = mutableMapOf<String, Int>()
        return originals.mapIndexed { i, original ->
            val base = original ?: "${prefix}_$i"
            var candidate = base
            var suffix = nextSuffix[base] ?: 2
            while ((candidate != original && candidate in reserved) || !used.add(candidate)) {
                candidate = "$base#${suffix++}"
            }
            nextSuffix[base] = suffix
            candidate
        }
    }

    private fun responseObject(raw: String): JSONObject {
        val input = JSONTokener(raw)
        val root = input.nextValue() as? JSONObject
        require(root != null && input.nextClean() == '\u0000') { "伴侣响应格式无效" }
        return root
    }

    fun parseSnapshot(raw: String): ManaSnapshot {
        val root = responseObject(raw)
        require(root.opt("schema_version") == 1) { "快照版本无效" }
        val generatedAt = (root.opt("generated_at") as? Number)?.toString()?.toLongOrNull()
        require(generatedAt != null && generatedAt > 0L) { "快照时间无效" }
        val daemonObj = requireNotNull(root.optJSONObject("daemon")) { "快照缺少伴侣状态" }
        val status = daemonObj.opt("status") as? String
        require(!status.isNullOrBlank() && (!daemonObj.has("stale") || daemonObj.opt("stale") is Boolean)) {
            "快照中的伴侣状态无效"
        }
        require((!root.has("credits") || root.optJSONObject("credits") != null) &&
            (!root.has("radar") || root.optJSONObject("radar") != null) &&
            (!root.has("recent_events") || root.optJSONArray("recent_events") != null)
        ) { "快照格式无效" }
        val daemon = DaemonHealth(
            status = status,
            stale = daemonObj.optBoolean("stale", false),
            pollLatencySeconds = daemonObj.optDoubleOrNull("poll_latency_seconds"),
            lastCodexSampleAt = daemonObj.optLongOrNull("last_codex_sample_at"),
            lastAntigravitySampleAt = daemonObj.optLongOrNull("last_antigravity_sample_at"),
            ntfyMode = NtfyMode.fromWire(daemonObj.optStringOrNull("ntfy_mode")),
            ntfyEnabled = daemonObj.optBoolean("ntfy_enabled", false),
            ntfyLastDeliveryAt = daemonObj.optLongOrNull("ntfy_last_delivery_at"),
            ntfyLastError = daemonObj.optStringOrNull("ntfy_last_error"),
        )

        val quotasArr = requireNotNull(root.optJSONArray("quotas")) { "快照缺少额度列表" }
        val quotaIds = quotasArr.uniqueIds("q")
        val quotas = buildList {
            for (i in 0 until quotasArr.length()) {
                val q = requireNotNull(quotasArr.optJSONObject(i)) { "额度窗口格式无效" }
                val remaining = requireNotNull(q.optDoubleOrNull("remaining_percent")) { "剩余额度无效" }
                add(
                    QuotaWindow(
                        id = quotaIds[i],
                        provider = q.optString("provider", "unknown"),
                        group = q.optString("group", "AI"),
                        label = q.optString("label", q.optString("id", "窗口")),
                        windowLabel = q.optString("window_label", ""),
                        durationMinutes = q.optDoubleOrNull("duration_minutes") ?: 0.0,
                        remainingPercent = remaining.coerceIn(0.0, 100.0),
                        resetsAt = q.optLongOrNull("resets_at"),
                        resetStatus = q.optString("reset_status", "unknown"),
                        source = q.optString("source", "unknown"),
                        observedAt = q.optLongOrNull("observed_at"),
                        stale = q.optBoolean("stale", false),
                        muted = q.optBoolean("muted", false),
                        pinned = q.optBoolean("pinned", false),
                    )
                )
            }
        }

        val creditsObj = root.optJSONObject("credits") ?: JSONObject()
        val codexBalObj = creditsObj.optJSONObject("codex_credits") ?: JSONObject()
        val codexCredObj = creditsObj.optJSONObject("codex_reset_credits") ?: JSONObject()
        val codexItemsArr = codexCredObj.optJSONArray("items") ?: JSONArray()
        val creditIds = codexItemsArr.uniqueIds("credit")
        val codexItems = buildList {
            for (i in 0 until codexItemsArr.length()) {
                val item = codexItemsArr.optJSONObject(i) ?: continue
                add(
                    ResetCreditItem(
                        id = creditIds[i],
                        expiresAt = item.optLongOrNull("expires_at"),
                        label = item.optString("label", "Codex 重置券"),
                    )
                )
            }
        }
        val agCredObj = creditsObj.optJSONObject("antigravity_ai_credits") ?: JSONObject()
        val credits = CreditsSummary(
            codexCredits = CodexCreditsBalance(
                status = codexBalObj.optString("status", "unavailable"),
                hasCredits = codexBalObj.optBoolean("has_credits", false),
                unlimited = codexBalObj.optBoolean("unlimited", false),
                balance = codexBalObj.optDoubleOrNull("balance"),
                planType = codexBalObj.optStringOrNull("plan_type"),
                observedAt = codexBalObj.optLongOrNull("observed_at"),
            ),
            codexResetCredits = CodexResetCredits(
                status = codexCredObj.optString("status", "unavailable"),
                availableCount = codexCredObj.optInt("available_count", codexItems.size),
                unknownExpiryCount = codexCredObj.optInt("unknown_expiry_count", 0),
                items = codexItems,
            ),
            antigravityAiCredits = AntigravityAiCredits(
                status = agCredObj.optString("status", "unavailable"),
                remainingAmount = agCredObj.optDoubleOrNull("remaining_amount"),
                planTier = agCredObj.optStringOrNull("plan_tier"),
                useG1Credits = agCredObj.optBoolOrNull("use_g1_credits"),
                observedAt = agCredObj.optLongOrNull("observed_at"),
            ),
        )

        val radarObj = root.optJSONObject("radar") ?: JSONObject()
        val sourcesObj = radarObj.optJSONObject("sources") ?: JSONObject()
        val sources = buildList {
            val keys = sourcesObj.keys()
            while (keys.hasNext()) {
                val key = keys.next()
                val s = sourcesObj.optJSONObject(key) ?: continue
                add(
                    RadarSourceState(
                        name = key,
                        status = s.optString("status", "unknown"),
                        lastSuccessAt = s.optLongOrNull("last_success_at"),
                        lastError = s.optStringOrNull("last_error"),
                    )
                )
            }
        }
        val ledgerArr = radarObj.optJSONArray("reset_ledger") ?: JSONArray()
        val ledger = buildList {
            for (i in 0 until ledgerArr.length()) {
                val item = ledgerArr.optJSONObject(i) ?: continue
                add(
                    RadarLedgerItem(
                        title = item.optString("title", ""),
                        date = item.optString("date", ""),
                        detail = item.optString("detail", ""),
                        url = item.optString("url", ""),
                        importance = item.optString("importance", "high").ifBlank { "high" },
                    )
                )
            }
        }
        val newsArr = radarObj.optJSONArray("news") ?: JSONArray()
        val news = buildList {
            for (i in 0 until newsArr.length()) {
                val item = newsArr.optJSONObject(i) ?: continue
                val title = item.optString("title", "")
                val summary = item.optString("summary", "")
                val rawImportance = item.optString("importance", "")
                val importance = if (rawImportance == "high" || rawImportance == "normal") {
                    rawImportance
                } else {
                    classifyRadarNewsImportance(title, summary)
                }
                add(
                    RadarNewsItem(
                        title = title,
                        publishedAt = item.optString("published_at", ""),
                        summary = summary,
                        url = item.optString("url", ""),
                        importance = importance,
                    )
                )
            }
        }
        val ratingsArr = radarObj.optJSONArray("ratings") ?: JSONArray()
        val ratings = buildList {
            for (i in 0 until ratingsArr.length()) {
                val item = ratingsArr.optJSONObject(i) ?: continue
                add(
                    RadarRatingItem(
                        model = item.optString("model", ""),
                        score = item.optDoubleOrNull("score") ?: 0.0,
                        sampleCount = item.optInt("sample_count", 0),
                    )
                )
            }
        }
        val speedArr = radarObj.optJSONArray("speed") ?: JSONArray()
        val speed = buildList {
            for (i in 0 until speedArr.length()) {
                val item = speedArr.optJSONObject(i) ?: continue
                add(
                    RadarSpeedItem(
                        model = item.optString("model", ""),
                        tokensPerSecond = item.optDoubleOrNull("tokens_per_second") ?: 0.0,
                        window = item.optString("window", "5m"),
                    )
                )
            }
        }
        val radar = RadarSnapshot(
            status = radarObj.optString("status", "unavailable"),
            updatedAt = radarObj.optLongOrNull("updated_at"),
            sources = sources,
            resetLedger = ledger,
            news = news,
            ratings = ratings,
            speed = speed,
        )

        val eventsArr = root.optJSONArray("recent_events") ?: JSONArray()
        val events = parseEventsArray(eventsArr)

        return ManaSnapshot(
            schemaVersion = 1,
            generatedAt = generatedAt,
            daemon = daemon,
            quotas = quotas,
            credits = credits,
            radar = radar,
            recentEvents = events,
            isDemo = false,
        )
    }

    fun parseEventsArray(arr: JSONArray): List<ManaEvent> = buildList {
        for (i in 0 until arr.length()) {
            val e = arr.optJSONObject(i) ?: continue
            add(
                ManaEvent(
                    eventId = normalizedEventId(e.opt("event_id") as? String) ?: "evt_$i",
                    provider = e.optString("provider", "system"),
                    kind = e.optString("kind", "info"),
                    priority = e.optInt("priority", 3),
                    title = e.optString("title", "Mana Moe 通知"),
                    message = e.optString("message", ""),
                    createdAt = e.optLongOrNull("created_at") ?: 0L,
                    deliveredNtfy = e.optBoolean("delivered_ntfy", false),
                )
            )
        }
    }

    fun parseNtfyNdjson(raw: String): List<ManaEvent> = buildList {
        raw.lineSequence()
            .map { it.trim() }
            .filter { it.isNotEmpty() }
            .forEach { line ->
                try {
                    val obj = JSONObject(line)
                    if (obj.optString("event") != "message") return@forEach
                    val title = obj.optString("title", "ntfy 推送")
                    val message = obj.optString("message", "")
                    val time = obj.optLongOrNull("time") ?: (System.currentTimeMillis() / 1000L)
                    val eventId = normalizedEventId(obj.opt("event_id") as? String)
                        ?: normalizedEventId(obj.opt("id") as? String)?.let { "ntfy:$it" }
                        ?: "ntfy:$time:${UUID.nameUUIDFromBytes("${title.length}:$title$message".toByteArray())}"
                    val priority = obj.optInt("priority", 3)
                    val provider = when {
                        title.contains("Gemini", ignoreCase = true) || title.contains("Antigravity", ignoreCase = true) -> "antigravity"
                        title.contains("Radar", ignoreCase = true) || title.contains("雷达") -> "radar"
                        else -> "codex"
                    }
                    val kind = when {
                        title.contains("重置券") || title.contains("到期") -> "credit"
                        title.contains("已重置") -> "reset"
                        title.contains("重置时间") -> "time"
                        title.contains("下降") || title.contains("预警") -> "drop"
                        else -> "ntfy"
                    }
                    add(
                        ManaEvent(
                            eventId = eventId,
                            provider = provider,
                            kind = kind,
                            priority = priority,
                            title = title,
                            message = message,
                            createdAt = time,
                            deliveredNtfy = true,
                        )
                    )
                } catch (_: Exception) {
                    // Ignore malformed NDJSON lines
                }
            }
    }.sortedByDescending { it.createdAt }.distinctBy { it.eventId }

    fun parseSettings(raw: String): DaemonSettings {
        val root = responseObject(raw)
        val ntfy = requireNotNull(root.optJSONObject("ntfy")) { "伴侣设置缺少 ntfy 配置" }
        val rules = requireNotNull(root.optJSONObject("rules")) { "伴侣设置缺少通知规则" }
        val quiet = rules.optJSONObject("quiet_hours") ?: JSONObject()
        val exclArr = rules.optJSONArray("excluded_windows") ?: JSONArray()
        val excluded = buildList {
            for (i in 0 until exclArr.length()) {
                val v = exclArr.optString(i)
                if (v.isNotBlank()) add(v)
            }
        }
        return DaemonSettings(
            ntfyMode = NtfyMode.fromWire(ntfy.optStringOrNull("mode")),
            ntfyTopicConfigured = ntfy.optBoolean("topic_configured", false),
            fallbackTimeoutSeconds = ntfy.optInt("fallback_timeout_seconds", 180),
            quotaDropStepPercent = rules.optDoubleOrNull("quota_drop_step_percent") ?: 3.0,
            lowQuotaThresholdPercent = rules.optDoubleOrNull("low_quota_threshold_percent") ?: 20.0,
            lowQuotaDropStepPercent = rules.optDoubleOrNull("low_quota_drop_step_percent") ?: 1.0,
            shortWindowDropStepPercent = rules.optDoubleOrNull("short_window_drop_step_percent") ?: 10.0,
            shortWindowLowDropStepPercent = rules.optDoubleOrNull("short_window_low_drop_step_percent") ?: 5.0,
            resetNotificationsEnabled = rules.optBoolean("reset_notifications_enabled", true),
            resetTimeNotificationsEnabled = rules.optBoolean("reset_time_notifications_enabled", true),
            creditExpiryNotificationsEnabled = rules.optBoolean("credit_expiry_notifications_enabled", true),
            radarNotificationsEnabled = rules.optBoolean("radar_notifications_enabled", true),
            excludedWindows = excluded,
            quietHours = QuietHoursConfig(
                enabled = quiet.optBoolean("enabled", false),
                start = quiet.optString("start", "01:00"),
                end = quiet.optString("end", "08:00"),
            ),
        )
    }

    fun buildSettingsPatchJson(previous: DaemonSettings, settings: DaemonSettings): String {
        fun JSONObject.changed(key: String, old: Any, value: Any) {
            if (old == value) return
            require(value !is Double || value.isFinite()) { "通知规则数值无效" }
            put(key, value)
        }

        val ntfy = JSONObject().apply {
            changed("mode", previous.ntfyMode.wireValue, settings.ntfyMode.wireValue)
            changed("fallback_timeout_seconds", previous.fallbackTimeoutSeconds, settings.fallbackTimeoutSeconds)
        }
        val rules = JSONObject().apply {
            changed("quota_drop_step_percent", previous.quotaDropStepPercent, settings.quotaDropStepPercent)
            changed("low_quota_threshold_percent", previous.lowQuotaThresholdPercent, settings.lowQuotaThresholdPercent)
            changed("low_quota_drop_step_percent", previous.lowQuotaDropStepPercent, settings.lowQuotaDropStepPercent)
            changed("short_window_drop_step_percent", previous.shortWindowDropStepPercent, settings.shortWindowDropStepPercent)
            changed("short_window_low_drop_step_percent", previous.shortWindowLowDropStepPercent, settings.shortWindowLowDropStepPercent)
            changed("reset_notifications_enabled", previous.resetNotificationsEnabled, settings.resetNotificationsEnabled)
            changed("reset_time_notifications_enabled", previous.resetTimeNotificationsEnabled, settings.resetTimeNotificationsEnabled)
            changed("credit_expiry_notifications_enabled", previous.creditExpiryNotificationsEnabled, settings.creditExpiryNotificationsEnabled)
            changed("radar_notifications_enabled", previous.radarNotificationsEnabled, settings.radarNotificationsEnabled)
            if (previous.excludedWindows != settings.excludedWindows) {
                put("excluded_windows", JSONArray(settings.excludedWindows))
            }
            val quiet = JSONObject().apply {
                changed("enabled", previous.quietHours.enabled, settings.quietHours.enabled)
                changed("start", previous.quietHours.start, settings.quietHours.start)
                changed("end", previous.quietHours.end, settings.quietHours.end)
            }
            if (quiet.length() != 0) put("quiet_hours", quiet)
        }
        val root = JSONObject()
        if (ntfy.length() != 0) root.put("ntfy", ntfy)
        if (rules.length() != 0) root.put("rules", rules)
        return root.toString()
    }

    fun buildManualCalibrationJson(req: ManualCalibrationRequest): String {
        require(req.remainingPercent.isFinite() && req.aiCreditsRemaining?.isFinite() != false) { "校准额度数值无效" }
        val bucket = JSONObject()
            .put("bucket_id", req.bucketId)
            .put("label", req.label)
            .put("group", req.group)
            .put("duration_minutes", req.durationMinutes)
            .put("remaining_percent", req.remainingPercent.coerceIn(0.0, 100.0))
        if (req.resetsAtEpochSeconds != null) {
            bucket.put("resets_at", req.resetsAtEpochSeconds)
        }
        val root = JSONObject()
            .put("source", "manual")
            .put("buckets", JSONArray().put(bucket))
        if (!req.planTier.isNullOrBlank()) root.put("plan_tier", req.planTier)
        if (req.aiCreditsRemaining != null) root.put("ai_credits_remaining", req.aiCreditsRemaining)
        if (req.useG1Credits != null) root.put("use_g1_credits", req.useG1Credits)
        return root.toString()
    }
}

object DemoSnapshotFactory {
    fun create(nowEpoch: Long = System.currentTimeMillis() / 1000L): ManaSnapshot = ManaSnapshot(
        schemaVersion = 1,
        generatedAt = nowEpoch,
        daemon = DaemonHealth(
            status = "demo",
            stale = false,
            pollLatencySeconds = 1.21,
            lastCodexSampleAt = nowEpoch - 1,
            lastAntigravitySampleAt = nowEpoch - 12,
            ntfyMode = NtfyMode.ALWAYS,
            ntfyEnabled = true,
            ntfyLastDeliveryAt = nowEpoch - 3600,
        ),
        quotas = listOf(
            QuotaWindow(
                id = "codex:codex:secondary:10080",
                provider = "codex",
                group = "Codex",
                label = "Codex · 每周额度",
                windowLabel = "每周额度",
                durationMinutes = 10080.0,
                remainingPercent = 2.0,
                resetsAt = nowEpoch + 193_000L,
                resetStatus = "scheduled",
                source = "demo",
                observedAt = nowEpoch - 1,
                stale = false,
                muted = false,
                pinned = true,
            ),
            QuotaWindow(
                id = "codex:codex:primary:300",
                provider = "codex",
                group = "Codex",
                label = "Codex · 5 小时额度",
                windowLabel = "5 小时额度",
                durationMinutes = 300.0,
                remainingPercent = 64.0,
                resetsAt = nowEpoch + 11_420L,
                resetStatus = "scheduled",
                source = "demo",
                observedAt = nowEpoch - 1,
                stale = false,
                muted = false,
                pinned = true,
            ),
            QuotaWindow(
                id = "antigravity:gemini-5h",
                provider = "antigravity",
                group = "Gemini",
                label = "Gemini 4 · 5 小时池",
                windowLabel = "5 小时额度",
                durationMinutes = 300.0,
                remainingPercent = 78.5,
                resetsAt = nowEpoch + 14_880L,
                resetStatus = "scheduled",
                source = "demo",
                observedAt = nowEpoch - 12,
                stale = false,
                muted = false,
                pinned = true,
            ),
            QuotaWindow(
                id = "antigravity:gemini-weekly",
                provider = "antigravity",
                group = "Gemini",
                label = "Gemini 4 · 每周总池",
                windowLabel = "每周额度",
                durationMinutes = 10080.0,
                remainingPercent = 91.2,
                resetsAt = nowEpoch + 412_000L,
                resetStatus = "scheduled",
                source = "demo",
                observedAt = nowEpoch - 12,
                stale = false,
                muted = false,
                pinned = true,
            ),
            QuotaWindow(
                id = "antigravity:partner-5h",
                provider = "antigravity",
                group = "Partner",
                label = "第三方模型 · 5 小时池",
                windowLabel = "5 小时额度",
                durationMinutes = 300.0,
                remainingPercent = 18.0,
                resetsAt = nowEpoch + 6_300L,
                resetStatus = "scheduled",
                source = "demo",
                observedAt = nowEpoch - 12,
                stale = false,
                muted = false,
                pinned = false,
            ),
        ),
        credits = CreditsSummary(
            codexCredits = CodexCreditsBalance(
                status = "ok",
                hasCredits = true,
                unlimited = false,
                balance = 123.45,
                planType = "pro",
                observedAt = nowEpoch - 1,
            ),
            codexResetCredits = CodexResetCredits(
                status = "ok",
                availableCount = 1,
                items = listOf(
                    ResetCreditItem(
                        id = "demo-credit-1",
                        expiresAt = nowEpoch + 82_800L,
                        label = "Codex 重置券 #1（示例）",
                    )
                ),
            ),
            antigravityAiCredits = AntigravityAiCredits(
                status = "ok",
                remainingAmount = 42.0,
                planTier = "Google AI Pro",
                useG1Credits = false,
                observedAt = nowEpoch - 12,
            ),
        ),
        radar = RadarSnapshot(
            status = "ok",
            updatedAt = nowEpoch - 180,
            sources = listOf(
                RadarSourceState("home", "ok", nowEpoch - 180, null),
                RadarSourceState("ratings", "ok", nowEpoch - 180, null),
                RadarSourceState("speed", "ok", nowEpoch - 120, null),
            ),
            resetLedger = listOf(
                RadarLedgerItem(
                    title = "连接 PC 伴侣后自动同步实时站方台账",
                    date = "示例数据",
                    detail = "在「设置」填入 PC 伴侣地址与 Bearer Token 即可切换真实数据。",
                    url = "https://codexradar.com/",
                )
            ),
            ratings = listOf(
                RadarRatingItem("gpt-6.1-terra", 4.7, 320),
                RadarRatingItem("gpt-5.6-sol", 4.6, 510),
            ),
            speed = listOf(
                RadarSpeedItem("gpt-6.1-terra", 112.4, "5m"),
                RadarSpeedItem("gpt-5.6-sol", 96.8, "5m"),
            ),
        ),
        recentEvents = listOf(
            ManaEvent(
                eventId = "demo-1",
                provider = "codex",
                kind = "drop",
                priority = 5,
                title = "Codex 额度下降提醒",
                message = "Codex · 每周额度：3% → 2%（低额度预警）",
                createdAt = nowEpoch - 900,
                deliveredNtfy = true,
            ),
            ManaEvent(
                eventId = "demo-2",
                provider = "antigravity",
                kind = "reset",
                priority = 3,
                title = "Gemini 额度已回蓝",
                message = "Gemini 4 · 5 小时池已重置至 100%",
                createdAt = nowEpoch - 5400,
                deliveredNtfy = true,
            ),
        ),
        isDemo = true,
    )
}
