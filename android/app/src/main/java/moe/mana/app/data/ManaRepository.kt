package moe.mana.app.data

import android.content.Context
import android.content.SharedPreferences
import moe.mana.app.model.DaemonSettings
import moe.mana.app.model.LocalAppConfig
import moe.mana.app.model.ManaEvent
import moe.mana.app.model.ManaJson
import moe.mana.app.model.ManaSnapshot
import moe.mana.app.model.ManualCalibrationRequest
import org.json.JSONObject
import java.io.BufferedReader
import java.io.InputStreamReader
import java.net.HttpURLConnection
import java.net.URL
import java.nio.charset.StandardCharsets
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlin.math.max

class ConfigStore(context: Context) {
    private val prefs: SharedPreferences =
        context.applicationContext.getSharedPreferences(PREF_NAME, Context.MODE_PRIVATE)

    fun loadConfig(): LocalAppConfig = LocalAppConfig(
        primaryBaseUrl = prefs.getString(KEY_PRIMARY_URL, DEFAULT_PRIMARY_URL) ?: DEFAULT_PRIMARY_URL,
        lanBaseUrl = prefs.getString(KEY_LAN_URL, "") ?: "",
        bearerToken = prefs.getString(KEY_BEARER_TOKEN, "") ?: "",
        ntfyTopicUrl = prefs.getString(KEY_NTFY_URL, "") ?: "",
        ntfyToken = prefs.getString(KEY_NTFY_TOKEN, "") ?: "",
        ntfyFallbackPollEnabled = prefs.getBoolean(KEY_NTFY_FALLBACK_POLL, true),
        foregroundPollSeconds = prefs.getInt(KEY_FG_POLL_SEC, 5).coerceIn(2, 60),
        backgroundSyncMinutes = prefs.getInt(KEY_BG_SYNC_MIN, 15).coerceIn(15, 120),
        followSystemTheme = prefs.getBoolean(KEY_FOLLOW_SYSTEM_THEME, true),
        forceDarkTheme = prefs.getBoolean(KEY_FORCE_DARK, true),
        liquidGlassEnabled = prefs.getBoolean(KEY_LIQUID_GLASS, true),
        localNotificationsEnabled = prefs.getBoolean(KEY_LOCAL_NOTIF, true),
    )

    fun saveConfig(config: LocalAppConfig) {
        prefs.edit()
            .putString(KEY_PRIMARY_URL, config.primaryBaseUrl.trim().trimEnd('/'))
            .putString(KEY_LAN_URL, config.lanBaseUrl.trim().trimEnd('/'))
            .putString(KEY_BEARER_TOKEN, config.bearerToken.trim())
            .putString(KEY_NTFY_URL, config.ntfyTopicUrl.trim().trimEnd('/'))
            .putString(KEY_NTFY_TOKEN, config.ntfyToken.trim())
            .putBoolean(KEY_NTFY_FALLBACK_POLL, config.ntfyFallbackPollEnabled)
            .putInt(KEY_FG_POLL_SEC, config.foregroundPollSeconds.coerceIn(2, 60))
            .putInt(KEY_BG_SYNC_MIN, config.backgroundSyncMinutes.coerceIn(15, 120))
            .putBoolean(KEY_FOLLOW_SYSTEM_THEME, config.followSystemTheme)
            .putBoolean(KEY_FORCE_DARK, config.forceDarkTheme)
            .putBoolean(KEY_LIQUID_GLASS, config.liquidGlassEnabled)
            .putBoolean(KEY_LOCAL_NOTIF, config.localNotificationsEnabled)
            .apply()
    }

    fun loadCachedSnapshot(): ManaSnapshot? {
        val raw = prefs.getString(KEY_CACHED_SNAPSHOT, null) ?: return null
        return runCatching { ManaJson.parseSnapshot(raw) }.getOrNull()
    }

    fun saveCachedSnapshot(rawJson: String, sourceLabel: String) {
        prefs.edit()
            .putString(KEY_CACHED_SNAPSHOT, rawJson)
            .putLong(KEY_LAST_SYNC_AT, System.currentTimeMillis() / 1000L)
            .putString(KEY_LAST_SYNC_SOURCE, sourceLabel)
            .apply()
    }

    fun lastSyncAt(): Long = prefs.getLong(KEY_LAST_SYNC_AT, 0L)
    fun lastSyncSource(): String = prefs.getString(KEY_LAST_SYNC_SOURCE, "none") ?: "none"

    fun loadQuotaOrder(): List<String> =
        prefs.getString(KEY_QUOTA_ORDER, "")
            .orEmpty()
            .lineSequence()
            .map { it.trim() }
            .filter { it.isNotEmpty() }
            .distinct()
            .toList()

    fun saveQuotaOrder(ids: List<String>) {
        val clean = ids.map { it.trim() }.filter { it.isNotEmpty() }.distinct()
        prefs.edit().putString(KEY_QUOTA_ORDER, clean.joinToString("\n")).apply()
    }

    fun loadNotifiedEventIds(): Set<String> = loadOrderedNotifiedEventIds().toSet()

    private fun loadOrderedNotifiedEventIds(): List<String> {
        val orderedRaw = prefs.getString(KEY_NOTIFIED_EVENT_ORDER, null)
        if (orderedRaw != null) {
            return orderedRaw.lineSequence()
                .map { it.trim() }
                .filter { it.isNotEmpty() }
                .distinct()
                .toList()
        }
        return prefs.getStringSet(KEY_NOTIFIED_EVENT_IDS, emptySet())
            ?.filter { it.isNotBlank() }
            ?.distinct()
            ?: emptyList()
    }

    fun recordNotifiedEventIds(newIds: Collection<String>) {
        val cleanNew = newIds.map { it.trim() }.filter { it.isNotEmpty() }
        if (cleanNew.isEmpty()) return
        val existing = loadOrderedNotifiedEventIds().toMutableList()
        for (id in cleanNew) {
            existing.remove(id)
            existing.add(id)
        }
        val trimmed = existing.takeLast(500)
        prefs.edit()
            .putString(KEY_NOTIFIED_EVENT_ORDER, trimmed.joinToString("\n"))
            .remove(KEY_NOTIFIED_EVENT_IDS)
            .commit()
    }

    fun loadNtfySince(): Long = prefs.getLong(KEY_NTFY_SINCE, 0L)

    fun saveNtfySince(epochSeconds: Long) {
        prefs.edit().putLong(KEY_NTFY_SINCE, epochSeconds).apply()
    }

    fun loadLastReadEventAt(): Long = prefs.getLong(KEY_LAST_READ_EVENT_AT, 0L)

    fun saveLastReadEventAt(epochSeconds: Long) {
        prefs.edit().putLong(KEY_LAST_READ_EVENT_AT, epochSeconds).apply()
    }

    fun loadFcmToken(): String = prefs.getString(KEY_FCM_TOKEN, "") ?: ""

    fun saveFcmToken(token: String) {
        val clean = token.trim()
        val prev = loadFcmToken()
        val editor = prefs.edit().putString(KEY_FCM_TOKEN, clean)
        if (clean != prev) {
            editor.putLong(KEY_FCM_REGISTERED_AT, 0L)
        }
        editor.apply()
    }

    fun loadFcmRegisteredAt(): Long = prefs.getLong(KEY_FCM_REGISTERED_AT, 0L)

    fun saveFcmRegisteredAt(epochSeconds: Long) {
        prefs.edit().putLong(KEY_FCM_REGISTERED_AT, epochSeconds).apply()
    }

    companion object {
        private const val PREF_NAME = "mana_moe_private_prefs"
        private const val DEFAULT_PRIMARY_URL = ""
        private const val KEY_PRIMARY_URL = "primary_base_url"
        private const val KEY_LAN_URL = "lan_base_url"
        private const val KEY_BEARER_TOKEN = "bearer_token"
        private const val KEY_NTFY_URL = "ntfy_topic_url"
        private const val KEY_NTFY_TOKEN = "ntfy_token"
        private const val KEY_NTFY_FALLBACK_POLL = "ntfy_fallback_poll"
        private const val KEY_FG_POLL_SEC = "fg_poll_sec"
        private const val KEY_BG_SYNC_MIN = "bg_sync_min"
        private const val KEY_FOLLOW_SYSTEM_THEME = "follow_system_theme"
        private const val KEY_FORCE_DARK = "force_dark"
        private const val KEY_LIQUID_GLASS = "liquid_glass_enabled"
        private const val KEY_LOCAL_NOTIF = "local_notif"
        private const val KEY_CACHED_SNAPSHOT = "cached_snapshot_json"
        private const val KEY_LAST_SYNC_AT = "last_sync_at"
        private const val KEY_LAST_SYNC_SOURCE = "last_sync_source"
        private const val KEY_QUOTA_ORDER = "quota_order_list"
        private const val KEY_NOTIFIED_EVENT_IDS = "notified_event_ids"
        private const val KEY_NOTIFIED_EVENT_ORDER = "notified_event_order_list"
        private const val KEY_NTFY_SINCE = "ntfy_since"
        private const val KEY_LAST_READ_EVENT_AT = "last_read_event_at"
        private const val KEY_FCM_TOKEN = "fcm_token"
        private const val KEY_FCM_REGISTERED_AT = "fcm_registered_at"
    }
}

data class SyncOutcome(
    val snapshot: ManaSnapshot?,
    val rawSnapshotJson: String?,
    val fallbackNtfyEvents: List<ManaEvent>,
    val sourceLabel: String,
    val errorMessage: String?,
)

class ManaApiClient(
    private val openConnection: (URL) -> HttpURLConnection = { it.openConnection() as HttpURLConnection },
    private val clockMs: () -> Long = System::currentTimeMillis,
) {
    @Volatile private var preferredBase: String? = null
    @Volatile private var lastLanProbeAtMs: Long = 0L

    internal fun orderedCandidates(
        config: LocalAppConfig,
        nowMs: Long = clockMs(),
    ): List<Pair<String, String>> = buildList {
        val lan = config.lanBaseUrl.trim().trimEnd('/')
        val remote = config.primaryBaseUrl.trim().trimEnd('/')
        if (lan.isNotBlank()) add("局域网" to lan)
        if (remote.isNotBlank() && remote != lan) {
            add("远程服务" to remote)
            if (size == 2 && preferredBase == remote && nowMs - lastLanProbeAtMs in 0L until 60_000L) reverse()
        }
    }

    private fun requestCompanion(
        config: LocalAppConfig,
        base: String,
        path: String,
        method: String = "GET",
        bodyJson: String? = null,
    ): Pair<Int, String> {
        val remote = config.primaryBaseUrl.trim().trimEnd('/')
        val probeLan = remote.isNotBlank() && base != remote
        if (probeLan) lastLanProbeAtMs = clockMs()
        val response = request(
            "$base/api/v1/$path", method, config.bearerToken, bodyJson,
            connectTimeoutMs = if (probeLan) 1_500 else 5_000,
            readTimeoutMs = if (probeLan) 4_000 else 8_000,
        )
        if (response.first in 200..299) preferredBase = base
        return response
    }

    private fun request(
        urlStr: String,
        method: String = "GET",
        bearerToken: String = "",
        bodyJson: String? = null,
        connectTimeoutMs: Int = 5_000,
        readTimeoutMs: Int = 8_000,
    ): Pair<Int, String> {
        val conn = openConnection(URL(urlStr)).apply {
            requestMethod = method
            connectTimeout = connectTimeoutMs
            readTimeout = readTimeoutMs
            instanceFollowRedirects = false
            setRequestProperty("Accept", "application/json")
            setRequestProperty("User-Agent", "ManaMoeAndroid/${moe.mana.app.BuildConfig.VERSION_NAME}")
            if (bearerToken.isNotBlank()) {
                setRequestProperty("Authorization", "Bearer $bearerToken")
            }
            if (bodyJson != null) {
                doOutput = true
                setRequestProperty("Content-Type", "application/json; charset=utf-8")
            }
        }
        try {
            if (bodyJson != null) {
                conn.outputStream.use { out ->
                    out.write(bodyJson.toByteArray(StandardCharsets.UTF_8))
                }
            }
            val code = conn.responseCode
            val stream = if (code in 200..299) conn.inputStream else conn.errorStream
            val body = stream?.use { s ->
                BufferedReader(InputStreamReader(s, StandardCharsets.UTF_8)).readText()
            } ?: ""
            return code to body
        } finally {
            conn.disconnect()
        }
    }

    fun syncSnapshot(config: LocalAppConfig, ntfySinceEpoch: Long): SyncOutcome {
        val candidates = orderedCandidates(config)
        var lastError: String? = null

        for ((label, base) in candidates) {
            try {
                val (code, body) = requestCompanion(config, base, "snapshot")
                if (code == 200) {
                    val snapshot = ManaJson.parseSnapshot(body)
                    // Best-effort heartbeat so PC daemon knows phone is alive when ntfy mode == fallback
                    runCatching {
                        requestCompanion(
                            config, base, "client/heartbeat", "POST",
                            JSONObject().put("client_id", "mana-moe-android").toString(),
                        )
                    }
                    return SyncOutcome(
                        snapshot = snapshot,
                        rawSnapshotJson = body,
                        fallbackNtfyEvents = emptyList(),
                        sourceLabel = label,
                        errorMessage = null,
                    )
                } else {
                    lastError = "$label HTTP $code"
                }
            } catch (e: Exception) {
                lastError = "$label 连接失败 (${e.javaClass.simpleName})"
            }
        }

        // Primary & LAN unreachable: try ntfy direct fallback if toggled on
        if (config.hasNtfyDirect()) {
            val ntfyResult = fetchNtfyFallbackEvents(config, ntfySinceEpoch)
            if (ntfyResult.isSuccess) {
                return SyncOutcome(
                    snapshot = null,
                    rawSnapshotJson = null,
                    fallbackNtfyEvents = ntfyResult.getOrDefault(emptyList()),
                    sourceLabel = "ntfy 兜底",
                    errorMessage = lastError,
                )
            } else {
                val ntfyErr = ntfyResult.exceptionOrNull()?.message ?: "ntfy 失败"
                lastError = listOfNotNull(lastError, "ntfy 兜底: $ntfyErr").joinToString(" | ")
            }
        }

        return SyncOutcome(
            snapshot = null,
            rawSnapshotJson = null,
            fallbackNtfyEvents = emptyList(),
            sourceLabel = "离线缓存",
            errorMessage = lastError ?: "未配置伴侣服务器地址",
        )
    }

    fun fetchNtfyFallbackEvents(config: LocalAppConfig, sinceEpoch: Long): Result<List<ManaEvent>> = runCatching {
        val base = config.ntfyTopicUrl.trim().trimEnd('/')
        require(base.startsWith("https://") || base.startsWith("http://")) { "ntfy 地址无效" }
        val sinceParam = if (sinceEpoch > 0L) sinceEpoch.toString() else "24h"
        val (code, body) = request(
            urlStr = "$base/json?poll=1&since=$sinceParam",
            method = "GET",
            bearerToken = config.ntfyToken,
            connectTimeoutMs = 6_000,
            readTimeoutMs = 10_000,
        )
        if (code != 200) throw IllegalStateException("HTTP $code")
        ManaJson.parseNtfyNdjson(body)
    }

    fun testConnection(config: LocalAppConfig): String {
        val candidates = orderedCandidates(config)
        if (candidates.isEmpty()) return "请先填写 PC 伴侣地址或局域网地址"
        val lines = mutableListOf<String>()
        for ((label, base) in candidates) {
            val health = runCatching {
                val (code, body) = request("$base/api/v1/health", "GET")
                if (code == 200) {
                    val obj = JSONObject(body)
                    "健康 OK (v${obj.optString("version", "?")})"
                } else {
                    "健康检查 HTTP $code"
                }
            }.getOrElse { "不可达 (${it.javaClass.simpleName})" }
            val auth = runCatching {
                val (code, _) = request("$base/api/v1/settings", "GET", config.bearerToken)
                when (code) {
                    200 -> "鉴权通过"
                    401 -> "Token 无效 (401)"
                    else -> "鉴权 HTTP $code"
                }
            }.getOrElse { "跳过" }
            lines += "$label: $health · $auth"
        }
        return lines.joinToString("\n")
    }

    fun fetchRemoteSettings(config: LocalAppConfig): Result<DaemonSettings> = runCatching {
        for ((_, base) in orderedCandidates(config)) {
            val res = runCatching {
                val (code, body) = requestCompanion(config, base, "settings")
                if (code == 200) ManaJson.parseSettings(body) else throw IllegalStateException("HTTP $code")
            }
            if (res.isSuccess) return res
        }
        throw IllegalStateException("无法获取 PC 伴侣设置")
    }

    fun patchRemoteSettings(config: LocalAppConfig, settings: DaemonSettings): Result<DaemonSettings> = runCatching {
        val payload = ManaJson.buildSettingsPatchJson(settings)
        for ((_, base) in orderedCandidates(config)) {
            val res = runCatching {
                val (code, body) = requestCompanion(config, base, "settings", "PATCH", payload)
                if (code == 200) ManaJson.parseSettings(body) else throw IllegalStateException("HTTP $code")
            }
            if (res.isSuccess) return res
        }
        throw IllegalStateException("保存 PC 伴侣设置失败")
    }

    fun ingestManualCalibration(config: LocalAppConfig, req: ManualCalibrationRequest): Result<Unit> = runCatching {
        val payload = ManaJson.buildManualCalibrationJson(req)
        for ((_, base) in orderedCandidates(config)) {
            val res = runCatching {
                val (code, _) = requestCompanion(config, base, "antigravity/ingest", "POST", payload)
                if (code in 200..299) Unit else throw IllegalStateException("HTTP $code")
            }
            if (res.isSuccess) return res
        }
        throw IllegalStateException("伴侣服务不可达，未能上传校准")
    }

    fun registerFcmToken(config: LocalAppConfig, fcmToken: String, device: String): Result<String> = runCatching {
        val remote = config.primaryBaseUrl.trim().trimEnd('/')
        require(remote.isNotBlank()) { "请先配置远程云中继地址后再注册 FCM" }
        require(fcmToken.isNotBlank()) { "FCM Token 为空" }
        val payload = JSONObject()
            .put("client_id", "mana-moe-android")
            .put("fcm_token", fcmToken)
            .put("device", device)
            .toString()
        val (code, body) = request("$remote/api/v1/fcm/register", "POST", config.bearerToken, payload)
        if (code !in 200..299) throw IllegalStateException("HTTP $code")
        val obj = JSONObject(body)
        val enabled = obj.optBoolean("fcm_enabled", false)
        val devices = obj.optInt("registered_devices", 1)
        if (enabled) "云中继 FCM 已就绪（已注册 $devices 台设备）" else "云中继 已保存 Token（等待服务端配置密钥）"
    }

    fun triggerTestPush(config: LocalAppConfig, channel: String = "both"): Result<String> = runCatching {
        val payload = JSONObject().put("channel", channel).toString()
        for ((label, base) in orderedCandidates(config)) {
            val res = runCatching {
                val (code, body) = requestCompanion(config, base, "test-push", "POST", payload)
                if (code == 200) {
                    val obj = JSONObject(body)
                    val ntfySent = obj.optBoolean("ntfy_sent", false)
                    val fcmSent = obj.optBoolean("fcm_sent", false)
                    val fcmErr = obj.optString("fcm_error", "")
                    val tags = buildList {
                        if (fcmSent) add("FCM 已发")
                        if (ntfySent) add("ntfy 已发")
                        if (!fcmSent && fcmErr.isNotBlank()) add("FCM:$fcmErr")
                    }
                    "$label 测试推送已触发" + if (tags.isNotEmpty()) "（${tags.joinToString(" · ")}）" else "（站内事件）"
                } else {
                    throw IllegalStateException("HTTP $code")
                }
            }
            if (res.isSuccess) return res
        }
        throw IllegalStateException("伴侣服务不可达")
    }
}

object TimeFormatters {
    fun formatCountdown(resetsAtEpoch: Long?, nowEpoch: Long): String {
        if (resetsAtEpoch == null || resetsAtEpoch <= 0L) return "待更新"
        val diff = resetsAtEpoch - nowEpoch
        if (diff <= 0L) return "已到点·等待刷新"
        val days = diff / 86_400L
        val hours = (diff % 86_400L) / 3_600L
        val mins = (diff % 3_600L) / 60L
        val secs = diff % 60L
        return when {
            days > 0L -> "${days}天 ${hours}时 ${mins}分"
            hours > 0L -> String.format(Locale.US, "%d时 %02d分 %02d秒", hours, mins, secs)
            else -> String.format(Locale.US, "%02d分 %02d秒", mins, secs)
        }
    }

    fun formatShortCountdown(resetsAtEpoch: Long?, nowEpoch: Long): String {
        if (resetsAtEpoch == null || resetsAtEpoch <= 0L) return "待更新"
        val diff = resetsAtEpoch - nowEpoch
        if (diff <= 0L) return "已到点"
        val days = diff / 86_400L
        val hours = (diff % 86_400L) / 3_600L
        val mins = (diff % 3_600L) / 60L
        return when {
            days > 0L -> "${days}天${hours}时"
            hours > 0L -> "${hours}时${mins}分"
            else -> "${max(1L, mins)}分"
        }
    }

    fun formatAbsoluteTime(epochSeconds: Long?): String {
        if (epochSeconds == null || epochSeconds <= 0L) return "待更新"
        val sdf = SimpleDateFormat("MM-dd HH:mm:ss", Locale.getDefault())
        return sdf.format(Date(epochSeconds * 1000L))
    }

    fun formatRelativeAge(epochSeconds: Long?, nowEpoch: Long): String {
        if (epochSeconds == null || epochSeconds <= 0L) return "从未同步"
        val diff = max(0L, nowEpoch - epochSeconds)
        return when {
            diff < 5L -> "刚刚"
            diff < 60L -> "${diff}秒前"
            diff < 3_600L -> "${diff / 60L}分钟前"
            diff < 86_400L -> "${diff / 3_600L}小时前"
            else -> "${diff / 86_400L}天前"
        }
    }

    fun creditUrgencyBadge(expiresAtEpoch: Long?, nowEpoch: Long): String? {
        if (expiresAtEpoch == null || expiresAtEpoch <= 0L) return "到期未知"
        val hoursLeft = (expiresAtEpoch - nowEpoch) / 3600.0
        return when {
            hoursLeft <= 0.0 -> "已过期"
            hoursLeft <= 1.0 -> "≤1小时 紧急"
            hoursLeft <= 6.0 -> "≤6小时 尽快用"
            hoursLeft <= 24.0 -> "≤24小时 提醒"
            hoursLeft <= 72.0 -> "≤3天 提醒"
            else -> "充裕"
        }
    }
}
