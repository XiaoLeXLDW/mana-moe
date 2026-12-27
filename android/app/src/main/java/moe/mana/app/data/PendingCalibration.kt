package moe.mana.app.data

import moe.mana.app.model.LocalAppConfig
import moe.mana.app.model.ManaJson
import moe.mana.app.model.ManaSnapshot
import moe.mana.app.model.ManualCalibrationRequest
import moe.mana.app.model.QuotaWindow
import org.json.JSONArray
import org.json.JSONObject
import java.security.MessageDigest
import java.util.Base64
import java.util.UUID

// Unpaired edits can follow the first pairing. Never forward an old PC's edits to a different PC.
internal fun LocalAppConfig.pendingKey(): String {
    if (!hasCompanionServer()) return "calibration_local"
    val identity = JSONArray(listOf(lanBaseUrl, primaryBaseUrl, bearerToken)).toString()
    val digest = MessageDigest.getInstance("SHA-256").digest(identity.toByteArray())
    return "calibration_" + Base64.getUrlEncoder().withoutPadding().encodeToString(digest)
}

internal fun List<PendingCalibration>.calibrationStatus(): String? = when {
    any { it.awaitingConfirmation } -> "校准待核实"
    isNotEmpty() -> "校准待同步"
    else -> null
}

internal data class PendingCalibration(
    val request: ManualCalibrationRequest,
    val savedAt: Long = System.currentTimeMillis() / 1000L,
    val requestId: String = UUID.randomUUID().toString(),
    val awaitingConfirmation: Boolean = false,
) {
    private val quotaId get() = "antigravity:${request.bucketId}"

    fun encode(): JSONObject = JSONObject(ManaJson.buildManualCalibrationJson(request))
        .put("saved_at", savedAt)
        .put("request_id", requestId)
        .put("awaiting_confirmation", awaitingConfirmation)

    fun matches(snapshot: ManaSnapshot): Boolean {
        val quota = snapshot.quotas.firstOrNull { it.id == quotaId } ?: return false
        return quota.source == "manual" && quota.remainingPercent == request.remainingPercent &&
            quota.resetsAt == request.resetsAtEpochSeconds &&
            (request.aiCreditsRemaining == null ||
                request.aiCreditsRemaining == snapshot.credits.antigravityAiCredits.remainingAmount)
    }

    fun overlay(snapshot: ManaSnapshot): ManaSnapshot = with(request) {
        val quota = QuotaWindow(
            id = quotaId, provider = "antigravity", group = group, label = label,
            windowLabel = if (durationMinutes >= 10080) "每周额度" else "${durationMinutes / 60} 小时额度",
            durationMinutes = durationMinutes.toDouble(), remainingPercent = remainingPercent,
            resetsAt = resetsAtEpochSeconds,
            resetStatus = if (resetsAtEpochSeconds != null) "scheduled" else "unknown",
            source = "manual", observedAt = savedAt, stale = false, muted = false, pinned = true,
        )
        val ai = snapshot.credits.antigravityAiCredits
        snapshot.copy(
            quotas = snapshot.quotas.filterNot { it.id == quotaId } + quota,
            credits = if (aiCreditsRemaining == null) snapshot.credits else snapshot.credits.copy(
                antigravityAiCredits = ai.copy(
                    status = "ok", remainingAmount = aiCreditsRemaining, observedAt = savedAt,
                    planTier = planTier ?: ai.planTier, useG1Credits = useG1Credits ?: ai.useG1Credits,
                )
            ),
        )
    }

    companion object {
        fun decode(raw: JSONObject): PendingCalibration {
            val bucket = raw.getJSONArray("buckets").getJSONObject(0)
            return PendingCalibration(
                request = ManualCalibrationRequest(
                    bucketId = bucket.getString("bucket_id"),
                    label = bucket.getString("label"),
                    group = bucket.getString("group"),
                    durationMinutes = bucket.getInt("duration_minutes"),
                    remainingPercent = bucket.getDouble("remaining_percent").also { require(it in 0.0..100.0) },
                    resetsAtEpochSeconds = if (bucket.has("resets_at")) bucket.getLong("resets_at") else null,
                    planTier = raw.optString("plan_tier").ifBlank { null },
                    aiCreditsRemaining = raw.optDouble("ai_credits_remaining").takeIf { it.isFinite() },
                    useG1Credits = if (raw.has("use_g1_credits")) raw.getBoolean("use_g1_credits") else null,
                ),
                savedAt = raw.getLong("saved_at"),
                requestId = raw.getString("request_id"),
                awaitingConfirmation = raw.optBoolean("awaiting_confirmation"),
            )
        }
    }
}
