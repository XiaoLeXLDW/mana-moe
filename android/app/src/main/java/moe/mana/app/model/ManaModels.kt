package moe.mana.app.model

import org.json.JSONArray
import org.json.JSONObject
import org.json.JSONTokener
import java.net.URI
import java.net.URISyntaxException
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
    val displayName: String = name,
    val provider: String = "codex",
    val tier: String = "community",
    val operatorGroup: String = "",
    val domain: String = "",
    val stale: Boolean = false,
    val itemCount: Int = 0,
)

data class RadarServiceStatus(
    val provider: String = "codex",
    val status: String = "unknown",
    val label: String = "",
    val source: String = "",
    val scope: String = "",
    val activeIncidents: Int = 0,
    val observedAt: Long? = null,
)

data class RadarTrackItem(
    val id: String = "",
    val provider: String = "codex",
    val track: String = "",
    val state: String = "unknown",
    val headline: String = "",
    val detail: String = "",
    val verification: String = "unverified",
    val independentEvidenceCount: Int = 0,
    val reportedBy: List<String> = emptyList(),
    val url: String = "",
    val updatedAt: String = "",
)

data class RadarIncidentItem(
    val id: String = "",
    val provider: String = "codex",
    val product: String = provider,
    val title: String = "",
    val status: String = "unknown",
    val impact: String = "",
    val summary: String = "",
    val source: String = "",
    val sourceName: String = "",
    val verification: String = "unverified",
    val startedAt: String = "",
    val updatedAt: String = "",
    val resolvedAt: String? = null,
    val startedAtEpoch: Long? = null,
    val active: Boolean = false,
    val url: String = "",
    val kind: String = "incident",
    val updatedAtEpoch: Long? = null,
    val reportedBy: List<String> = emptyList(),
)

data class RadarLedgerItem(
    val title: String,
    val date: String,
    val detail: String,
    val url: String,
    val importance: String = "high",
    val id: String = "",
    val provider: String = "codex",
    val product: String = provider,
    val kind: String = "",
    val phase: String = "",
    val verification: String = "community",
    val source: String = "",
    val sourceName: String = "",
    val reportedBy: List<String> = emptyList(),
    val independentEvidenceCount: Int = 0,
    val primaryVerified: Boolean = false,
    val evidenceUrls: List<String> = emptyList(),
    val publishedAt: String = "",
    val publishedAtEpoch: Long? = null,
    val ledgerEvent: String = "",
    val ledgerKind: String = "",
    val dateBasis: String = "",
    val confirmation: String = "",
) {
    val isHighImportance: Boolean get() = importance.equals("high", ignoreCase = true)
}

data class RadarNewsItem(
    val title: String,
    val publishedAt: String,
    val summary: String,
    val url: String,
    val importance: String = "normal",
    val id: String = "",
    val provider: String = "codex",
    val product: String = provider,
    val kind: String = "news",
    val phase: String = "",
    val verification: String = "community",
    val source: String = "",
    val sourceName: String = "",
    val reportedBy: List<String> = emptyList(),
    val independentEvidenceCount: Int = 0,
    val primaryVerified: Boolean = false,
    val publishedAtEpoch: Long? = null,
    val evidenceUrls: List<String> = emptyList(),
) {
    val isHighImportance: Boolean get() = importance.equals("high", ignoreCase = true)
}

data class RadarRatingItem(
    val model: String,
    val score: Double,
    val sampleCount: Int,
    val provider: String = "codex",
    val source: String = "",
    val sourceName: String = "",
    val scale: Double = 10.0,
    val metric: String = "community_rating",
)

data class RadarSpeedItem(
    val model: String,
    val tokensPerSecond: Double,
    val window: String,
    val provider: String = "codex",
    val source: String = "",
    val sourceName: String = "",
    val samples: Int = 0,
    val devices: Int = 0,
    val lowSample: Boolean = false,
)

data class RadarSnapshot(
    val status: String = "unavailable",
    val updatedAt: Long? = null,
    val sources: List<RadarSourceState> = emptyList(),
    val resetLedger: List<RadarLedgerItem> = emptyList(),
    val news: List<RadarNewsItem> = emptyList(),
    val ratings: List<RadarRatingItem> = emptyList(),
    val speed: List<RadarSpeedItem> = emptyList(),
    val serviceStatus: List<RadarServiceStatus> = emptyList(),
    val tracks: List<RadarTrackItem> = emptyList(),
    val incidents: List<RadarIncidentItem> = emptyList(),
)

fun isSafeHttpsUrl(raw: String): Boolean {
    if (raw.length !in 1..2048 || raw.toByteArray().size > 2048) return false
    // Validate strictly before handing a link to Android's more permissive Uri.parse.
    val uri = try {
        URI(raw)
    } catch (_: URISyntaxException) {
        return false
    }
    return uri.scheme.equals("https", ignoreCase = true) && !uri.host.isNullOrBlank() &&
        uri.rawUserInfo == null && (uri.port == -1 || uri.port in 1..65535) &&
        uri.rawQuery == null && uri.rawFragment == null
}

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

        val radar = parseRadar(root.optJSONObject("radar") ?: JSONObject())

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

    private fun JSONObject.text(key: String, fallback: String = ""): String =
        (opt(key) as? String)?.takeIf { it.isNotBlank() } ?: fallback

    private fun JSONObject.count(key: String): Int =
        optLongOrNull(key)?.coerceIn(0L, Int.MAX_VALUE.toLong())?.toInt() ?: 0

    private fun JSONObject.strings(key: String): List<String> {
        val array = optJSONArray(key) ?: return emptyList()
        return (0 until array.length()).mapNotNull { i ->
            (array.opt(i) as? String)?.trim()?.takeIf { it.isNotEmpty() }
        }.distinct()
    }

    private inline fun <T> JSONObject.mapItems(key: String, transform: (JSONObject) -> T): List<T> {
        val array = optJSONArray(key) ?: return emptyList()
        return (0 until array.length()).mapNotNull { i -> array.optJSONObject(i)?.let(transform) }
    }

    private inline fun <T> JSONObject.mapEntries(key: String, transform: (String, JSONObject) -> T): List<T> {
        val entries = optJSONObject(key) ?: return emptyList()
        return buildList {
            for (id in entries.keys()) {
                val value = entries.optJSONObject(id) ?: continue
                add(transform(id, value))
            }
        }
    }

    private fun JSONObject.radarSources(key: String) = mapEntries(key) { id, item ->
        RadarSourceState(
            name = id,
            status = item.text("status", "unknown"),
            lastSuccessAt = item.optLongOrNull("last_success_at"),
            lastError = item.optStringOrNull("last_error"),
            displayName = item.text("name", id),
            provider = item.text("provider", "codex"),
            tier = item.text("tier", "community"),
            operatorGroup = item.text("operator_group"),
            domain = item.text("domain"),
            stale = item.optBoolean("stale", false),
            itemCount = item.count("item_count"),
        )
    }

    private fun parseRadar(radar: JSONObject) = RadarSnapshot(
        status = radar.text("status", "unavailable"),
        updatedAt = radar.optLongOrNull("updated_at")?.takeIf { it > 0L },
        sources = radar.radarSources("source_meta").ifEmpty { radar.radarSources("sources") },
        serviceStatus = radar.mapEntries("service_status") { provider, item ->
            RadarServiceStatus(
                provider = provider,
                status = item.text("status", "unknown"),
                label = item.text("label"),
                source = item.text("source"),
                scope = item.text("scope"),
                activeIncidents = item.count("active_incidents"),
                observedAt = item.optLongOrNull("observed_at"),
            )
        },
        tracks = radar.mapItems("tracks") { item ->
            RadarTrackItem(
                id = item.text("id"),
                provider = item.text("provider", "codex"),
                track = item.text("track"),
                state = item.text("state", "unknown"),
                headline = item.text("headline"),
                detail = item.text("detail"),
                verification = item.text("verification", "unverified"),
                independentEvidenceCount = item.count("independent_evidence_count"),
                reportedBy = item.strings("reported_by"),
                url = item.text("url"),
                updatedAt = item.text("updated_at"),
            )
        },
        incidents = radar.mapItems("incidents") { item ->
            val provider = item.text("provider", "codex")
            RadarIncidentItem(
                id = item.text("id"),
                provider = provider,
                product = item.text("product", provider),
                title = item.text("title"),
                status = item.text("status", "unknown"),
                impact = item.text("impact"),
                summary = item.text("summary"),
                source = item.text("source"),
                sourceName = item.text("source_name"),
                verification = item.text("verification", "unverified"),
                startedAt = item.text("started_at"),
                updatedAt = item.text("updated_at"),
                resolvedAt = item.text("resolved_at").ifBlank { null },
                startedAtEpoch = item.optLongOrNull("started_at_epoch"),
                active = item.optBoolean("active", false),
                url = item.text("url"),
                kind = item.text("kind", "incident"),
                updatedAtEpoch = item.optLongOrNull("updated_at_epoch"),
                reportedBy = item.strings("reported_by"),
            )
        },
        resetLedger = radar.mapItems("reset_ledger") { item ->
            val provider = item.text("provider", "codex")
            RadarLedgerItem(
                title = item.text("title"),
                date = item.text("date"),
                detail = item.text("detail"),
                url = item.text("url"),
                importance = item.text("importance", "high"),
                id = item.text("id"),
                provider = provider,
                product = item.text("product", provider),
                kind = item.text("kind"),
                phase = item.text("phase"),
                verification = item.text("verification", "community"),
                source = item.text("source"),
                sourceName = item.text("source_name"),
                reportedBy = item.strings("reported_by"),
                independentEvidenceCount = item.count("independent_evidence_count"),
                primaryVerified = item.optBoolean("primary_verified", false),
                evidenceUrls = item.strings("evidence_urls").filter(::isSafeHttpsUrl),
                publishedAt = item.text("published_at"),
                publishedAtEpoch = item.optLongOrNull("published_at_epoch"),
                ledgerEvent = item.text("ledger_event"),
                ledgerKind = item.text("ledger_kind"),
                dateBasis = item.text("date_basis"),
                confirmation = item.text("confirmation"),
            )
        },
        news = radar.mapItems("news") { item ->
            val title = item.text("title")
            val summary = item.text("summary")
            val provider = item.text("provider", "codex")
            RadarNewsItem(
                title = title,
                publishedAt = item.text("published_at"),
                summary = summary,
                url = item.text("url"),
                importance = when (val value = item.text("importance")) {
                    "high", "normal" -> value
                    else -> classifyRadarNewsImportance(title, summary)
                },
                id = item.text("id"),
                provider = provider,
                product = item.text("product", provider),
                kind = item.text("kind", "news"),
                phase = item.text("phase"),
                verification = item.text("verification", "community"),
                source = item.text("source"),
                sourceName = item.text("source_name"),
                reportedBy = item.strings("reported_by"),
                independentEvidenceCount = item.count("independent_evidence_count"),
                primaryVerified = item.optBoolean("primary_verified", false),
                publishedAtEpoch = item.optLongOrNull("published_at_epoch"),
                evidenceUrls = item.strings("evidence_urls").filter(::isSafeHttpsUrl),
            )
        },
        ratings = radar.mapItems("ratings") { item ->
            RadarRatingItem(
                model = item.text("model"),
                score = item.optDoubleOrNull("score")?.coerceAtLeast(0.0) ?: 0.0,
                sampleCount = item.count("sample_count"),
                provider = item.text("provider", "codex"),
                source = item.text("source"),
                sourceName = item.text("source_name"),
                scale = item.optDoubleOrNull("scale")?.takeIf { it > 0.0 } ?: 10.0,
                metric = item.text("metric", "community_rating"),
            )
        },
        speed = radar.mapItems("speed") { item ->
            RadarSpeedItem(
                model = item.text("model"),
                tokensPerSecond = item.optDoubleOrNull("tokens_per_second")?.coerceAtLeast(0.0) ?: 0.0,
                window = item.text("window", "5m"),
                provider = item.text("provider", "codex"),
                source = item.text("source"),
                sourceName = item.text("source_name"),
                samples = item.count("samples"),
                devices = item.count("devices"),
                lowSample = item.optBoolean("low_sample", false),
            )
        },
    )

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

    private val radarSequence = Regex("[0-9a-f]{64}")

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
                    val companionRadar = title == "Mana Moe Radar"
                    val sequence = obj.text("sequence_id").takeIf { companionRadar && radarSequence.matches(it) }
                    val eventId = normalizedEventId(obj.opt("event_id") as? String)
                        ?: sequence?.let { "evt_radar_$it" }
                        ?: normalizedEventId(obj.opt("id") as? String)?.let { "ntfy:$it" }
                        ?: "ntfy:$time:${UUID.nameUUIDFromBytes("${title.length}:$title$message".toByteArray())}"
                    val priority = obj.optInt("priority", 3)
                    // ntfy can strip non-ASCII title characters and put the full title on line one.
                    val firstLine = message.substringBefore('\n').trim()
                    val hasOriginalTitle = companionRadar && firstLine.startsWith("Radar · ") && '\n' in message
                    val radarTitle = "$title $firstLine"
                    val provider = when {
                        title.contains("Radar", ignoreCase = true) || title.contains("雷达") ||
                            message.contains("雷达") || firstLine.contains("Radar", ignoreCase = true) ||
                            radarTitle.contains("Codex 站方重置台账") || radarTitle.contains("Codex 重要情报") ||
                            obj.strings("tags").any { it.equals("radar", true) || it.equals("mana_radar", true) || it == "雷达" } -> "radar"
                        title.contains("Gemini", ignoreCase = true) || title.contains("Antigravity", ignoreCase = true) -> "antigravity"
                        else -> "codex"
                    }
                    val kind = when {
                        provider == "radar" -> when {
                            radarTitle.contains("重要雷达 (") || radarTitle.contains("摘要") ||
                                (radarTitle.contains("重要情报（") && radarTitle.contains(" 条）")) -> "radar_digest"
                            radarTitle.replace("重置雷达", "").contains("重置") || radarTitle.contains("发卡") -> "reset_ledger"
                            else -> "news"
                        }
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
                            title = if (hasOriginalTitle) firstLine else title,
                            message = if (hasOriginalTitle) message.substringAfter('\n') else message,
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
                RadarSourceState("home", "ok", nowEpoch - 180, null, "Codex Radar", itemCount = 7),
                RadarSourceState("codex_reset", "ok", nowEpoch - 180, null, "Codex Reset", itemCount = 3),
                RadarSourceState("geminiradar_ledger", "ok", nowEpoch - 180, null, "Gemini Radar", "antigravity", itemCount = 2),
                RadarSourceState("openai_summary", "ok", nowEpoch - 180, null, "OpenAI 状态概览", tier = "official"),
                RadarSourceState("google_cloud_incidents", "ok", nowEpoch - 180, null, "Google Cloud 状态", "antigravity", "official"),
                RadarSourceState("speed", "ok", nowEpoch - 180, null, "Agent Speed", "both"),
                RadarSourceState("tokrate_speed", "ok", nowEpoch - 180, null, "Tokrate", "both"),
                RadarSourceState("ratings", "ok", nowEpoch - 180, null, "Codex Radar 评分"),
                RadarSourceState("geminiradar_iq", "ok", nowEpoch - 180, null, "Gemini Radar 基准", "antigravity"),
            ),
            serviceStatus = listOf(
                RadarServiceStatus("codex", "operational", "Codex 服务正常", "openai_summary", "Codex API / CLI", 0, nowEpoch - 180),
                RadarServiceStatus("antigravity", "operational", "企业版服务正常", "google_cloud_incidents", "Gemini Code Assist", 0, nowEpoch - 180),
            ),
            tracks = listOf(
                RadarTrackItem(
                    id = "codex:hard_reset", track = "hard_reset", state = "completed",
                    headline = "Codex 额度已重置", verification = "corroborated", independentEvidenceCount = 2,
                    reportedBy = listOf("home", "codex_reset"), updatedAt = "今天 08:12",
                ),
                RadarTrackItem(
                    id = "antigravity:banked_reset", provider = "antigravity", track = "banked_reset",
                    state = "scheduled", headline = "Gemini 重置卡发放预告", verification = "unverified",
                    reportedBy = listOf("geminiradar_ledger"), updatedAt = "今天 09:20",
                ),
            ),
            incidents = listOf(
                RadarIncidentItem(
                    id = "demo-incident", provider = "antigravity", product = "antigravity_enterprise",
                    title = "Gemini Code Assist 请求延迟升高", status = "resolved", impact = "minor",
                    summary = "受影响的企业版请求已恢复正常。", source = "google_cloud_incidents",
                    sourceName = "Google Cloud 状态", verification = "official",
                    startedAt = "昨天 15:10", resolvedAt = "昨天 15:32", url = "https://example.org/status",
                ),
            ),
            resetLedger = listOf(
                RadarLedgerItem(
                    title = "Codex 本轮额度恢复", date = "今天 08:12",
                    detail = "两个独立监测站均观察到额度恢复，个人到账情况以蓝条页为准。",
                    url = "https://example.org/reset", id = "demo-reset", kind = "direct_reset", phase = "confirmed",
                    verification = "corroborated", reportedBy = listOf("home", "codex_reset"), independentEvidenceCount = 2,
                ),
            ),
            news = listOf(
                RadarNewsItem(
                    "Gemini 企业版增加用量提示", "今天 09:30", "接近额度上限时，编辑器会显示剩余用量。",
                    "https://example.org/news", provider = "antigravity", sourceName = "Gemini Radar", kind = "release",
                ),
            ),
            ratings = listOf(
                RadarRatingItem("gpt-6-astra-max", 8.8, 32, source = "ratings", sourceName = "Codex Radar 评分"),
                RadarRatingItem("gemini-4-high", 150.0, 60, "antigravity", "geminiradar_iq", "Gemini Radar 基准", 150.0, "benchmark_iq"),
            ),
            speed = listOf(
                RadarSpeedItem("gpt-6-astra-max", 35.56, "5m", "codex", "speed", "Agent Speed", 2480, 148),
                RadarSpeedItem("gpt-6-astra-max", 40.4, "24h", "codex", "tokrate_speed", "Tokrate", 1214, 14),
                RadarSpeedItem("gemini-4-high", 68.5, "5m", "antigravity", "speed", "Agent Speed", 42, 3, true),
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
