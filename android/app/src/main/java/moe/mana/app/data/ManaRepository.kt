package moe.mana.app.data

import android.content.Context
import android.content.SharedPreferences
import android.os.Build
import moe.mana.app.Pairing
import moe.mana.app.model.DaemonSettings
import moe.mana.app.model.LocalAppConfig
import moe.mana.app.model.ManaEvent
import moe.mana.app.model.ManaJson
import moe.mana.app.model.ManaSnapshot
import moe.mana.app.model.ManualCalibrationRequest
import moe.mana.app.model.normalizedEventId
import moe.mana.app.notify.ManaNotifier
import moe.mana.app.widget.ManaWidgetUpdater
import org.json.JSONArray
import org.json.JSONObject
import org.json.JSONTokener
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.nio.charset.StandardCharsets
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.UUID
import kotlin.math.max

// A running companion may have an expired quota sample while its radar poll is current.
private val ManaSnapshot.currentRadarAt: Long
    get() = if (daemon.status == "running" && (radar.status == "ok" || radar.status == "partial_failure")) {
        radar.updatedAt ?: 0L
    } else 0L

private fun ManaSnapshot.hasRadarState(raw: String): Boolean = currentRadarAt > 0L ||
    (daemon.status == "running" && radar.updatedAt == null &&
        radar.status in setOf("disabled", "unavailable", "partial_failure") &&
        JSONObject(raw).optJSONObject("radar")?.opt("status") == radar.status)

// updated_at tracks the last successful poll. It can be absent or unchanged
// when the companion reports a new state, even if its quotas are stale.
private fun ManaSnapshot.hasNewerRadarThan(
    other: ManaSnapshot, otherHasRadar: Boolean = true,
    radarGeneratedAt: Long = generatedAt, otherRadarGeneratedAt: Long = other.generatedAt,
): Boolean {
    // Never re-enable a complete, explicitly disabled snapshot from a fallback.
    if (!other.isOffline && other.radar.status == "disabled" && radar.status != "disabled") return false
    if (!otherHasRadar) return true
    if (currentRadarAt > 0L && other.currentRadarAt > 0L && currentRadarAt != other.currentRadarAt) {
        return currentRadarAt > other.currentRadarAt
    }
    if (radarGeneratedAt != otherRadarGeneratedAt) return radarGeneratedAt > otherRadarGeneratedAt
    return radar.status != "ok" && other.radar.status == "ok"
}

private fun JSONObject.withRadarFrom(raw: String): String {
    val incoming = JSONObject(raw)
    put("radar", incoming.getJSONObject("radar"))
    fun events(root: JSONObject): List<JSONObject> {
        val array = root.optJSONArray("recent_events") ?: return emptyList()
        return (0 until array.length()).mapNotNull { array.optJSONObject(it) }
    }
    // Keep quota history from the trusted base. A newer Radar poll can
    // contribute its own events even when the Codex sample has expired.
    val radarEvents = events(incoming).filter {
        it.optString("provider") == "radar" && normalizedEventId(it.opt("event_id") as? String) != null
    }
    if (radarEvents.isNotEmpty()) {
        val merged = (radarEvents + events(this)).distinctBy { it.optString("event_id") }
            .sortedByDescending { it.optLong("created_at") }.take(50)
        put("recent_events", JSONArray(merged))
    }
    return toString()
}

internal const val RADAR_ONLY_SOURCE = "额度已过期"

class ConfigStore internal constructor(private val prefs: SharedPreferences) {
    constructor(context: Context) : this(context.applicationContext.getSharedPreferences(PREF_NAME, Context.MODE_PRIVATE))

    fun clientId(): String = synchronized(lock) {
        prefs.getString(KEY_CLIENT_ID, null)?.takeIf { it.isNotBlank() } ?: run {
            val id = "mana-android-${UUID.randomUUID()}"
            prefs.edit().putString(KEY_CLIENT_ID, id).apply()
            id
        }
    }

    fun withCurrentBinding(revision: Long, action: () -> Unit): Boolean = synchronized(lock) {
        if (!isCurrent(revision)) return false
        action()
        true
    }

    fun isCurrent(revision: Long): Boolean = prefs.getLong(KEY_REVISION, 0L) == revision

    fun loadConfig(): LocalAppConfig = synchronized(lock) { readConfig() }

    private fun readConfig() = LocalAppConfig(
        pairingRevision = prefs.getLong(KEY_REVISION, 0L),
        allowCleartextLan = prefs.getBoolean(KEY_ALLOW_HTTP_LAN, false),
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

    // All ConfigStore instances share this lock, including WorkManager and FCM.
    fun saveConfig(config: LocalAppConfig, rebind: Boolean = false): LocalAppConfig = synchronized(lock) {
        val previous = readConfig()
        val next = config.copy(
            primaryBaseUrl = config.primaryBaseUrl.trim().trimEnd('/'),
            lanBaseUrl = config.lanBaseUrl.trim().trimEnd('/'),
            bearerToken = config.bearerToken.trim(),
            ntfyTopicUrl = config.ntfyTopicUrl.trim().trimEnd('/'),
            ntfyToken = config.ntfyToken.trim(),
        )
        Pairing.validateConfig(next)
        val changed = rebind || previous.primaryBaseUrl != next.primaryBaseUrl ||
            previous.lanBaseUrl != next.lanBaseUrl || previous.bearerToken != next.bearerToken ||
            previous.ntfyTopicUrl != next.ntfyTopicUrl || previous.ntfyToken != next.ntfyToken
        val editor = prefs.edit()
            .putString(KEY_PRIMARY_URL, next.primaryBaseUrl)
            .putString(KEY_LAN_URL, next.lanBaseUrl)
            .putString(KEY_BEARER_TOKEN, next.bearerToken)
            .putString(KEY_NTFY_URL, next.ntfyTopicUrl)
            .putString(KEY_NTFY_TOKEN, next.ntfyToken)
            .putBoolean(KEY_ALLOW_HTTP_LAN, next.allowCleartextLan)
        if (changed || previous.allowCleartextLan != next.allowCleartextLan) {
            editor.putLong(KEY_REVISION, previous.pairingRevision + 1L)
        }
        if (changed) {
            parsedCache = null
            editor.remove(KEY_CACHED_SNAPSHOT).remove(KEY_RADAR_GENERATED_AT)
                .remove(KEY_LAST_SYNC_AT).remove(KEY_LAST_SYNC_SOURCE)
                .remove(KEY_OFFLINE).remove(KEY_NTFY_SINCE).remove(KEY_LAST_READ_EVENT_AT)
                .remove(KEY_NOTIFIED_EVENT_ORDER).remove(KEY_NOTIFIED_EVENT_IDS)
                .remove(KEY_FCM_REGISTERED_AT).remove(KEY_FCM_ENABLED).remove(KEY_FCM_DEVICES)
            if (!previous.hasCompanionServer() && next.hasCompanionServer()) {
                val local = pending(previous)
                if (local.isNotEmpty()) {
                    val merged = (pending(next) + local).associateBy { it.request.bucketId }.values
                    editor.putString(next.pendingKey(), encodePending(merged)).remove(previous.pendingKey())
                }
            }
        }
        editor.apply()
        readConfig()
    }

    // Never write connection fields here, even when a text field has an unsaved draft.
    fun savePreferences(config: LocalAppConfig): LocalAppConfig = synchronized(lock) {
        prefs.edit()
            .putBoolean(KEY_NTFY_FALLBACK_POLL, config.ntfyFallbackPollEnabled)
            .putInt(KEY_FG_POLL_SEC, config.foregroundPollSeconds.coerceIn(2, 60))
            .putInt(KEY_BG_SYNC_MIN, config.backgroundSyncMinutes.coerceIn(15, 120))
            .putBoolean(KEY_FOLLOW_SYSTEM_THEME, config.followSystemTheme)
            .putBoolean(KEY_FORCE_DARK, config.forceDarkTheme)
            .putBoolean(KEY_LIQUID_GLASS, config.liquidGlassEnabled)
            .putBoolean(KEY_LOCAL_NOTIF, config.localNotificationsEnabled)
            .apply()
        readConfig()
    }

    private fun parseCached(raw: String): ManaSnapshot? =
        parsedCache?.takeIf { it.first === raw }?.second ?: runCatching { ManaJson.parseSnapshot(raw) }.getOrNull()

    fun loadCachedSnapshot(): ManaSnapshot? {
        val (raw, offline, edits) = synchronized(lock) {
            Triple(prefs.getString(KEY_CACHED_SNAPSHOT, null), prefs.getBoolean(KEY_OFFLINE, false), pending(readConfig()))
        }
        // Both widget sizes and the foreground can use the result of the network parse.
        val cached = raw?.let(::parseCached)
        if (cached == null && edits.isEmpty()) return null
        val base = cached ?: ManaSnapshot()
        val snapshot = if (offline) base.copy(daemon = base.daemon.copy(stale = true)) else base
        return edits.fold(snapshot) { previous, edit -> edit.overlay(previous) }
    }

    internal fun recordSync(revision: Long, outcome: SyncOutcome): Boolean = withCurrentBinding(revision) {
        val raw = outcome.rawSnapshotJson
        val snapshot = outcome.snapshot
        val fresh = snapshot != null && !snapshot.isOffline && raw != null
        val editor = prefs.edit().putString(KEY_LAST_SYNC_SOURCE, outcome.sourceLabel).putBoolean(KEY_OFFLINE, !fresh)
        val previousRaw = prefs.getString(KEY_CACHED_SNAPSHOT, null)
        val previous = previousRaw?.let(::parseCached)
        // Keep the radar's generation time separate from the quota snapshot's generated_at.
        val previousAt = prefs.getLong(KEY_RADAR_GENERATED_AT, previous?.generatedAt ?: 0L)
        val hasRadar = snapshot != null && raw != null && snapshot.hasRadarState(raw)
        val hadRadar = previous != null && previous.hasRadarState(previousRaw)
        val keepRadar = snapshot != null && hadRadar &&
            previous.hasNewerRadarThan(snapshot, hasRadar, previousAt, outcome.radarGeneratedAt)
        if (fresh) {
            val stored = if (keepRadar) JSONObject(raw).withRadarFrom(previousRaw) else raw
            parsedCache = stored to if (keepRadar) ManaJson.parseSnapshot(stored) else snapshot
            editor.putString(KEY_CACHED_SNAPSHOT, stored)
                .putLong(KEY_RADAR_GENERATED_AT, if (keepRadar) previousAt else outcome.radarGeneratedAt)
                .putLong(KEY_LAST_SYNC_AT, System.currentTimeMillis() / 1000L)
        } else if (hasRadar && !keepRadar) {
            editor.putLong(KEY_RADAR_GENERATED_AT, outcome.radarGeneratedAt)
            // Merge into the original wire data, never the view with pending calibrations overlaid.
            val newEvents = snapshot.recentEvents.any { it.provider == "radar" && previous?.recentEvents?.contains(it) != true }
            if (!hadRadar || previous.radar != snapshot.radar || newEvents) {
                val base = if (previous != null) JSONObject(previousRaw) else JSONObject()
                    .put("schema_version", 1)
                    .put("generated_at", snapshot.generatedAt)
                    .put("daemon", JSONObject().put("status", "running").put("stale", true))
                    .put("quotas", JSONArray())
                val merged = base.withRadarFrom(raw)
                parsedCache = merged to ManaJson.parseSnapshot(merged)
                editor.putString(KEY_CACHED_SNAPSHOT, merged)
            }
        }
        editor.apply()
    }

    internal fun pending(config: LocalAppConfig): List<PendingCalibration> = synchronized(lock) {
        val raw = prefs.getString(config.pendingKey(), null) ?: return emptyList()
        val array = runCatching { JSONArray(raw) }.getOrNull() ?: return emptyList()
        (0 until array.length()).mapNotNull { index ->
            runCatching { PendingCalibration.decode(array.getJSONObject(index)) }.getOrNull()
        }
    }

    private fun encodePending(edits: Collection<PendingCalibration>) = JSONArray(edits.map { it.encode() }).toString()

    internal fun stage(config: LocalAppConfig, edit: PendingCalibration) = withCurrentBinding(config.pairingRevision) {
        val previous = pending(config)
        val old = previous.find { it.request.bucketId == edit.request.bucketId }
        val request = edit.request.copy(aiCreditsRemaining = edit.request.aiCreditsRemaining ?: old?.request?.aiCreditsRemaining)
        val next = previous.filterNot { it == old } + edit.copy(request = request)
        prefs.edit().putString(config.pendingKey(), encodePending(next)).apply()
    }

    internal fun updatePending(config: LocalAppConfig, requestId: String, remove: Boolean) =
        withCurrentBinding(config.pairingRevision) {
            val next = pending(config).mapNotNull {
                when {
                    it.requestId != requestId -> it
                    remove -> null
                    else -> it.copy(awaitingConfirmation = true)
                }
            }
            prefs.edit().putString(config.pendingKey(), encodePending(next)).apply()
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

    fun recordNotifiedEventIds(newIds: Collection<String>): Boolean {
        val cleanNew = newIds.map { it.trim() }.filter { it.isNotEmpty() }
        if (cleanNew.isEmpty()) return true
        val existing = loadOrderedNotifiedEventIds().toMutableSet()
        for (id in cleanNew) {
            existing.remove(id)
            existing.add(id)
        }
        val trimmed = existing.toList().takeLast(500)
        return prefs.edit()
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

    fun saveFcmToken(token: String) = synchronized(lock) {
        val clean = token.trim()
        if (loadFcmToken() != clean) {
            prefs.edit().putString(KEY_FCM_TOKEN, clean)
                .remove(KEY_FCM_REGISTERED_AT).remove(KEY_FCM_ENABLED).remove(KEY_FCM_DEVICES).apply()
        }
    }

    fun loadFcmRegistration(): FcmRegistration? = synchronized(lock) {
        val at = prefs.getLong(KEY_FCM_REGISTERED_AT, 0L)
        if (at <= 0 || !prefs.contains(KEY_FCM_ENABLED) || loadFcmToken().isBlank()) return null
        FcmRegistration(prefs.getBoolean(KEY_FCM_ENABLED, false), prefs.getInt(KEY_FCM_DEVICES, 0), at)
    }

    internal fun saveFcmRegistration(revision: Long, token: String, result: FcmRegistration?) = synchronized(lock) {
        if (!isCurrent(revision) || token != loadFcmToken()) return@synchronized false
        val editor = prefs.edit()
        if (result == null) {
            editor.remove(KEY_FCM_REGISTERED_AT).remove(KEY_FCM_ENABLED).remove(KEY_FCM_DEVICES)
        } else {
            editor.putLong(KEY_FCM_REGISTERED_AT, result.registeredAt).putBoolean(KEY_FCM_ENABLED, result.enabled)
                .putInt(KEY_FCM_DEVICES, result.devices)
        }
        editor.apply()
        true
    }

    companion object {
        private val lock = Any()
        @Volatile private var parsedCache: Pair<String, ManaSnapshot>? = null
        private const val KEY_CLIENT_ID = "client_id"
        private const val KEY_REVISION = "pairing_revision"
        private const val KEY_ALLOW_HTTP_LAN = "allow_cleartext_lan"
        private const val KEY_OFFLINE = "snapshot_offline"
        private const val KEY_FCM_ENABLED = "fcm_enabled"
        private const val KEY_FCM_DEVICES = "fcm_devices"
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
        private const val KEY_RADAR_GENERATED_AT = "radar_generated_at"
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
    val snapshot: ManaSnapshot? = null,
    val rawSnapshotJson: String? = null,
    val fallbackNtfyEvents: List<ManaEvent> = emptyList(),
    val sourceLabel: String = "离线缓存",
    val errorMessage: String? = null,
    val retryable: Boolean = false,
    val calibrationMessage: String? = null,
    internal val radarGeneratedAt: Long = snapshot?.generatedAt ?: 0L,
)

enum class Endpoint { LAN, RELAY }

data class WriteResult<T>(val endpoint: Endpoint, val value: T) {
    fun message(lanSuccess: String): String =
        if (endpoint == Endpoint.RELAY) "已提交至中继，等待电脑同步" else lanSuccess
}

data class FcmRegistration(val enabled: Boolean, val devices: Int, val registeredAt: Long) {
    val ready: Boolean get() = registeredAt > 0L && enabled
    val message: String get() = when {
        ready -> "云中继 FCM 已就绪（已注册 $devices 台设备）"
        !enabled -> "服务端未启用 FCM"
        else -> "FCM 等待注册"
    }
}

private class HttpFailure(val code: Int) : IOException("HTTP $code")
private class UnconfirmedWrite : IOException("发送后未收到确认，请核对结果，未自动转发")
internal fun Throwable.isRetryable(): Boolean = when (this) {
    is HttpFailure -> code == 408 || code == 429 || code in 500..599
    is UnconfirmedWrite -> false
    else -> this is IOException
}

internal const val MAX_RESPONSE_BYTES = 2 * 1024 * 1024

internal fun readResponse(stream: InputStream, maxBytes: Int = MAX_RESPONSE_BYTES): String {
    val bytes = ByteArrayOutputStream()
    val buffer = ByteArray(8192)
    while (true) {
        val count = stream.read(buffer, 0, minOf(buffer.size, maxBytes - bytes.size() + 1))
        if (count < 0) break
        require(bytes.size() + count <= maxBytes) { "响应超过 ${maxBytes / 1024} KiB" }
        bytes.write(buffer, 0, count)
    }
    return bytes.toString(StandardCharsets.UTF_8.name())
}

class ManaApiClient(
    private val openConnection: (URL) -> HttpURLConnection = {
        (if (it.protocol == "http") it.openConnection(java.net.Proxy.NO_PROXY) else it.openConnection()) as HttpURLConnection
    },
    private val clockMs: () -> Long = System::currentTimeMillis,
    private val clientId: String = "mana-android-${UUID.randomUUID()}",
    private val lanAllowed: (LocalAppConfig) -> Boolean = { false },
    private val openLan: (URL, Long) -> HttpURLConnection = { _, _ -> error("未确认当前局域网") },
    private val isCurrent: (Long) -> Boolean = { true },
) {
    @Volatile private var preferredBase: String? = null
    @Volatile private var lastLanProbeAtMs: Long = 0L

    private fun HttpURLConnection.prepareJsonRequest(method: String, connectMs: Int = 5_000, readMs: Int = 8_000) {
        requestMethod = method
        connectTimeout = connectMs
        readTimeout = readMs
        instanceFollowRedirects = false
        useCaches = false
        setRequestProperty("Accept", "application/json")
        setRequestProperty("User-Agent", "ManaMoeAndroid/${moe.mana.app.BuildConfig.VERSION_NAME}")
    }

    private fun HttpURLConnection.writeJson(body: String, contentType: String = "application/json; charset=utf-8") {
        val bytes = body.toByteArray(StandardCharsets.UTF_8)
        doOutput = true
        setRequestProperty("Content-Type", contentType)
        setFixedLengthStreamingMode(bytes.size)
        outputStream.use { it.write(bytes) }
    }

    // The QR code grants a single exchange, independent of any existing binding or fallback endpoint.
    fun exchangePairingCode(
        lanBaseUrl: String,
        code: String,
        openPairingLan: (URL) -> HttpURLConnection = { throw IOException("未确认当前局域网") },
    ): Result<String> = runCatching {
        val base = lanBaseUrl.trim().trimEnd('/')
        require(Pairing.isValidUrl(base, lan = true))
        Pairing.validateCode(code)
        val url = URL("$base/api/v1/pairing/exchange")
        val conn = if (base.isCleartextLan()) openPairingLan(url) else openConnection(url)
        val body = try {
            conn.prepareJsonRequest("POST")
            conn.writeJson(JSONObject().put("code", code).toString(), "application/json")
            val status = conn.responseCode
            if (status != 200) throw HttpFailure(status)
            conn.inputStream.use { readResponse(it, 64 * 1024) }
        } finally {
            conn.disconnect()
        }
        val json = JSONTokener(body)
        val response = json.nextValue() as JSONObject
        require(json.nextClean() == '\u0000' && response.opt("ok") == true)
        val token = response.opt("token") as String
        Pairing.validateToken(token)
        token
    }.recoverCatching { failure ->
        // Parser and transport exceptions can include the code, token or response body.
        val message = when {
            failure is HttpFailure && failure.code == 401 -> "一次性配对码无效、已使用或已过期，请在电脑端刷新二维码后重试"
            failure is HttpFailure && failure.code == 429 -> "尝试过于频繁，请稍后再试"
            failure is IOException && failure !is HttpFailure ->
                "无法连接电脑局域网以兑换一次性配对码，请确保手机与电脑在同一局域网且电脑端正在运行"
            else -> "一次性配对码兑换失败，请在电脑端刷新二维码后重试"
        }
        error(message)
    }

    internal fun orderedCandidates(
        config: LocalAppConfig,
        nowMs: Long = clockMs(),
    ): List<Pair<String, String>> = buildList {
        val lan = config.lanBaseUrl.trim().trimEnd('/')
        val remote = config.primaryBaseUrl.trim().trimEnd('/')
        val cleartext = lan.isCleartextLan()
        if (Pairing.isValidUrl(lan, lan = true) && (!cleartext || config.allowCleartextLan && lanAllowed(config))) {
            add("局域网" to lan)
        }
        if (remote != lan && Pairing.isValidUrl(remote)) {
            add("远程服务" to remote)
            // Even a confirmed HTTP LAN is fallback-only when HTTPS is available.
            if (size == 2 && (cleartext || preferredBase == remote && nowMs - lastLanProbeAtMs in 0L until 60_000L)) {
                reverse()
            }
        }
    }

    private fun request(
        config: LocalAppConfig,
        base: String,
        path: String,
        method: String = "GET",
        token: String = config.bearerToken,
        bodyJson: String? = null,
        requestId: String? = null,
    ): Pair<Int, String> {
        val revision = config.pairingRevision
        check(isCurrent(revision)) { "配对已变更" }
        val lan = base == config.lanBaseUrl.trim().trimEnd('/')
        val probeLan = lan && config.primaryBaseUrl.isNotBlank()
        val directNtfy = path.startsWith("/json?")
        val url = URL(base + path)
        val conn = if (base.isCleartextLan()) {
            check(lan && !directNtfy && config.allowCleartextLan && lanAllowed(config)) { "请先确认当前局域网" }
            openLan(url, revision)
        } else openConnection(url)
        try {
            conn.prepareJsonRequest(
                method,
                connectMs = if (directNtfy) 6_000 else if (probeLan) 1_500 else 5_000,
                readMs = if (directNtfy) 10_000 else if (probeLan) 4_000 else 8_000,
            )
            if (token.isNotBlank()) conn.setRequestProperty("Authorization", "Bearer $token")
            if (requestId != null) conn.setRequestProperty("Idempotency-Key", requestId)
            if (bodyJson != null) conn.writeJson(bodyJson)
            val code = conn.responseCode
            val stream = if (code in 200..299) conn.inputStream else conn.errorStream
            val body = stream?.use { readResponse(it) }.orEmpty()
            return code to body
        } finally {
            conn.disconnect()
        }
    }

    private fun health(config: LocalAppConfig, base: String): Endpoint {
        val (code, body) = request(config, base, "/api/v1/health", token = "")
        if (code != 200) throw HttpFailure(code)
        val info = JSONObject(body)
        require(info.opt("ok") == true) { "伴侣服务未就绪" }
        return when (info.optString("app")) {
            "mana-moe-daemon" -> Endpoint.LAN
            "mana-moe-relay" -> {
                require(!base.isCleartextLan()) { "明文局域网地址不是 PC 伴侣" }
                Endpoint.RELAY
            }
            else -> error("无法识别伴侣服务")
        }
    }

    private fun readCompanion(config: LocalAppConfig, base: String, path: String): String {
        if (base != config.primaryBaseUrl.trim().trimEnd('/')) lastLanProbeAtMs = clockMs()
        if (base.isCleartextLan()) health(config, base)
        val (code, body) = request(config, base, "/api/v1/$path")
        if (code != 200) throw HttpFailure(code)
        preferredBase = base
        return body
    }

    fun syncSnapshot(config: LocalAppConfig, ntfySinceEpoch: Long): SyncOutcome {
        val candidates = orderedCandidates(config)
        var lastError: String? = if (candidates.isEmpty() && config.hasCompanionServer()) {
            "没有可用的安全地址，请检查 HTTPS 或在设置中重新确认当前局域网"
        } else null
        var retryable = false
        var offline: String? = null
        var radarOnly: SyncOutcome? = null
        for ((label, base) in candidates) {
            try {
                val body = readCompanion(config, base, "snapshot")
                val snapshot = ManaJson.parseSnapshot(body)
                if (snapshot.isOffline) {
                    // Prefer a complete snapshot from another eligible endpoint if available.
                    val previous = radarOnly?.snapshot
                    if (snapshot.hasRadarState(body) && (previous == null || snapshot.hasNewerRadarThan(previous))) {
                        radarOnly = SyncOutcome(snapshot, body, sourceLabel = RADAR_ONLY_SOURCE)
                    }
                    offline = if (snapshot.daemon.status == "waiting_for_pc") "等待电脑首次同步" else "电脑离线或数据已过期"
                    if (config.lanBaseUrl.trim().isCleartextLan()) break
                    continue
                }
                runCatching {
                    request(
                        config, base, "/api/v1/client/heartbeat", "POST",
                        bodyJson = JSONObject().put("client_id", clientId).toString(),
                        requestId = UUID.randomUUID().toString(),
                    )
                }
                // The relay may still have fresh quotas but an older radar poll than the LAN.
                val newer = radarOnly?.snapshot
                val newerRaw = radarOnly?.rawSnapshotJson
                if (newer != null && newerRaw != null && snapshot.daemon.status == "running" &&
                    newer.hasNewerRadarThan(snapshot, snapshot.hasRadarState(body))
                ) {
                    val merged = JSONObject(body).withRadarFrom(newerRaw)
                    return SyncOutcome(
                        ManaJson.parseSnapshot(merged), merged, sourceLabel = label, radarGeneratedAt = newer.generatedAt,
                    )
                }
                return SyncOutcome(snapshot, body, sourceLabel = label)
            } catch (e: Exception) {
                retryable = retryable || e.isRetryable()
                lastError = if (e is HttpFailure) "$label ${e.message}" else "$label 同步失败 (${e.javaClass.simpleName})"
            }
        }
        if (radarOnly != null) offline = "部分额度已过期，等待电脑重新采集。"
        val fallback = radarOnly ?: SyncOutcome(sourceLabel = if (offline != null) "电脑离线" else "离线缓存")
        if (config.hasNtfyDirect()) {
            val result = fetchNtfyFallbackEvents(config, ntfySinceEpoch)
            result.onSuccess {
                return fallback.copy(
                    fallbackNtfyEvents = it,
                    sourceLabel = radarOnly?.sourceLabel ?: if (offline == null) "ntfy 兜底" else "电脑离线 · ntfy 兜底",
                    errorMessage = offline ?: lastError,
                )
            }.onFailure {
                retryable = retryable || it.isRetryable()
                lastError = listOfNotNull(offline ?: lastError, "ntfy 兜底失败 (${it.javaClass.simpleName})").joinToString(" · ")
            }
        }
        return fallback.copy(
            errorMessage = if (config.hasNtfyDirect()) lastError else offline ?: lastError ?: "未配置伴侣服务器地址",
            retryable = retryable,
        )
    }

    fun fetchNtfyFallbackEvents(config: LocalAppConfig, sinceEpoch: Long): Result<List<ManaEvent>> = runCatching {
        val base = config.ntfyTopicUrl.trim().trimEnd('/')
        require(Pairing.isValidUrl(base)) { "ntfy 非回环地址必须使用 HTTPS" }
        val since = if (sinceEpoch > 0L) sinceEpoch.toString() else "24h"
        val (code, body) = request(config, base, "/json?poll=1&since=$since", token = config.ntfyToken)
        if (code != 200) throw HttpFailure(code)
        ManaJson.parseNtfyNdjson(body)
    }

    fun testConnection(config: LocalAppConfig): String {
        val candidates = orderedCandidates(config)
        if (candidates.isEmpty()) return "请保存有效的 HTTPS 地址或确认当前局域网"
        return candidates.joinToString("\n") { (label, base) ->
            runCatching {
                val endpoint = health(config, base)
                val (code, _) = request(config, base, "/api/v1/settings")
                val result = when (code) {
                    200 -> "鉴权通过"
                    401 -> "Token 无效 (401)"
                    else -> "鉴权 HTTP $code"
                }
                "$label ($endpoint) · $result"
            }.getOrElse { "$label 健康检查未通过 (${it.javaClass.simpleName})" }
        }
    }

    fun fetchRemoteSettings(config: LocalAppConfig): Result<DaemonSettings> = runCatching {
        for ((_, base) in orderedCandidates(config)) {
            val res = runCatching { ManaJson.parseSettings(readCompanion(config, base, "settings")) }
            if (res.isSuccess) return res
        }
        throw IllegalStateException("无法获取 PC 伴侣设置")
    }

    // Select an endpoint with a read-only probe. Once a write may have reached that endpoint,
    // never replay it on the other one, even on timeout or a malformed acknowledgement.
    private fun <T> writeCompanion(
        config: LocalAppConfig,
        path: String,
        method: String,
        payload: String,
        requestId: String,
        relayOnly: Boolean = false,
        parse: (String) -> T,
    ): WriteResult<T> {
        var lastFailure: Throwable? = null
        for ((_, base) in orderedCandidates(config)) {
            if (relayOnly && base != config.primaryBaseUrl.trim().trimEnd('/')) continue
            val endpoint = runCatching { health(config, base) }.onFailure { lastFailure = it }.getOrNull() ?: continue
            if (relayOnly && endpoint != Endpoint.RELAY) continue
            val (code, response) = try {
                request(config, base, "/api/v1/$path", method, bodyJson = payload, requestId = requestId)
            } catch (_: Exception) {
                throw UnconfirmedWrite()
            }
            if (code !in 200..299) throw HttpFailure(code)
            return WriteResult(endpoint, runCatching { parse(response) }.getOrElse { throw UnconfirmedWrite() })
        }
        throw lastFailure ?: IllegalStateException("没有可用的伴侣服务")
    }

    fun patchRemoteSettings(
        config: LocalAppConfig, previous: DaemonSettings, updated: DaemonSettings,
    ): Result<WriteResult<DaemonSettings>> = runCatching {
        val patch = ManaJson.buildSettingsPatchJson(previous, updated)
        require(patch != "{}") { "设置没有变化" }
        writeCompanion(config, "settings", "PATCH", patch, UUID.randomUUID().toString(), parse = ManaJson::parseSettings)
    }

    fun ingestManualCalibration(
        config: LocalAppConfig, req: ManualCalibrationRequest, requestId: String = UUID.randomUUID().toString(),
    ): Result<WriteResult<Unit>> = runCatching {
        writeCompanion(config, "antigravity/ingest", "POST", ManaJson.buildManualCalibrationJson(req), requestId) {
            val ack = JSONObject(it)
            require(ack.opt("ok") == true && ack.opt("queued") != false)
        }
    }

    fun registerFcmToken(config: LocalAppConfig, fcmToken: String, device: String): Result<FcmRegistration> = runCatching {
        val remote = config.primaryBaseUrl.trim().trimEnd('/')
        require(remote.isNotBlank()) { "请先配置远程云中继地址后再注册 FCM" }
        require(Pairing.isValidUrl(remote)) { "云中继非回环地址必须使用 HTTPS" }
        require(fcmToken.isNotBlank()) { "FCM Token 为空" }
        val payload = JSONObject()
            .put("client_id", clientId)
            .put("fcm_token", fcmToken)
            .put("device", device)
            .toString()
        val (code, body) = request(
            config, remote, "/api/v1/fcm/register", "POST",
            bodyJson = payload, requestId = UUID.randomUUID().toString(),
        )
        if (code !in 200..299) throw HttpFailure(code)
        val obj = JSONObject(body)
        require(obj.opt("ok") == true && obj.opt("fcm_enabled") is Boolean) { "FCM 注册未获确认" }
        FcmRegistration(obj.getBoolean("fcm_enabled"), obj.optInt("registered_devices", 0), clockMs() / 1000L)
    }

    fun triggerTestPush(config: LocalAppConfig, channel: String = "both"): Result<WriteResult<String>> = runCatching {
        val payload = JSONObject().put("channel", channel).toString()
        writeCompanion(config, "test-push", "POST", payload, UUID.randomUUID().toString(), relayOnly = channel == "fcm") {
            val obj = JSONObject(it)
            require(obj.opt("ok") == true)
            val tags = buildList {
                if (obj.optBoolean("fcm_sent")) add("FCM 已发")
                if (obj.optBoolean("ntfy_sent")) add("ntfy 已发")
                if (obj.opt("fcm_error") is String && obj.getString("fcm_error").isNotBlank()) add("FCM 发送失败")
            }
            "测试推送已触发" + if (tags.isNotEmpty()) "（${tags.joinToString(" · ")}）" else "（站内事件）"
        }
    }
}

class ManaRepository(context: Context) {
    private val app = context.applicationContext
    val store = ConfigStore(app)
    internal val lan = TrustedLan(app)
    val api = ManaApiClient(
        clientId = store.clientId(),
        lanAllowed = lan::allowed,
        openLan = lan::open,
        isCurrent = store::isCurrent,
    )

    fun registerFcm(config: LocalAppConfig, token: String): Result<FcmRegistration> = synchronized(registrationLock) {
        if (store.loadFcmToken() != token || !store.isCurrent(config.pairingRevision)) {
            return Result.failure(IllegalStateException("注册信息已更新"))
        }
        val device = "${Build.MANUFACTURER} ${Build.MODEL}".trim()
        val result = api.registerFcmToken(config, token, device)
        store.saveFcmRegistration(config.pairingRevision, token, result.getOrNull())
        result
    }

    // One writer across foreground, widgets and push-triggered work. Never hold the
    // preference lock while waiting on the network.
    fun sync(config: LocalAppConfig): SyncOutcome = synchronized(syncLock) {
        val revision = config.pairingRevision
        if (!store.isCurrent(revision)) return SyncOutcome()
        var message: String? = null
        var retryUpload = false
        val pending = if (config.hasCompanionServer()) store.pending(config) else emptyList()
        for (edit in pending) {
            if (edit.awaitingConfirmation) continue
            val result = api.ingestManualCalibration(config, edit.request, edit.requestId)
            result.onSuccess {
                store.updatePending(config, edit.requestId, remove = true)
                message = it.message("已将 ${edit.request.label} 校准同步到 PC 伴侣")
            }.onFailure {
                if (it is UnconfirmedWrite) {
                    store.updatePending(config, edit.requestId, remove = false)
                    message = "校准发送后未收到确认，请核对电脑，必要时重新保存校准"
                }
                retryUpload = it.isRetryable()
            }
            if (result.isFailure) break
        }
        if (!store.isCurrent(revision)) return SyncOutcome()
        val outcome = api.syncSnapshot(config, store.loadNtfySince())
        if (!store.recordSync(revision, outcome)) return SyncOutcome()
        if (outcome.snapshot != null && !outcome.snapshot.isOffline) {
            for (edit in pending) {
                if (edit.awaitingConfirmation && edit.matches(outcome.snapshot)) {
                    store.updatePending(config, edit.requestId, remove = true)
                }
            }
        }
        val stored = outcome.snapshot?.let { store.loadCachedSnapshot() }
        if (stored != null && (!stored.isOffline || stored.currentRadarAt > 0L)) {
            val events = if (stored.isOffline) stored.recentEvents.filter { it.provider == "radar" } else stored.recentEvents
            ManaNotifier.dispatchUnseenEvents(app, store, events, revision)
        }
        if (outcome.fallbackNtfyEvents.isNotEmpty()) {
            ManaNotifier.dispatchUnseenEvents(app, store, outcome.fallbackNtfyEvents, revision, ntfy = true)
        }
        ManaWidgetUpdater.updateAll(app)
        // The foreground must show the same merged snapshot as the widgets.
        val result = if (stored !== outcome.snapshot) {
            outcome.copy(snapshot = stored, rawSnapshotJson = null)
        } else outcome
        result.copy(calibrationMessage = message, retryable = retryUpload || outcome.retryable)
    }

    companion object {
        private val syncLock = Any()
        private val registrationLock = Any()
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
