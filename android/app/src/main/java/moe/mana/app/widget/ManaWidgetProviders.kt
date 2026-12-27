package moe.mana.app.widget

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.os.SystemClock
import android.widget.RemoteViews
import moe.mana.app.MainActivity
import moe.mana.app.R
import moe.mana.app.data.ConfigStore
import moe.mana.app.data.TimeFormatters
import moe.mana.app.data.calibrationStatus
import moe.mana.app.model.DemoSnapshotFactory
import moe.mana.app.model.ManaSnapshot
import moe.mana.app.model.QuotaSeverity
import moe.mana.app.model.QuotaWindow
import moe.mana.app.sync.ManaSyncWorker
import kotlin.math.roundToInt

private const val ACTION_WIDGET_REFRESH = "moe.mana.app.ACTION_WIDGET_REFRESH"
private const val ACTION_MIUI_WIDGET_UPDATE = "miui.appwidget.action.APPWIDGET_UPDATE"
private const val EXPOSURE_INTERVAL_SECONDS = 30L
private val exposureThrottle = WidgetExposureThrottle()

internal class WidgetExposureThrottle {
    private var lastEnqueuedAtMillis: Long? = null

    @Synchronized
    fun shouldEnqueue(lastSyncAtSeconds: Long, nowSeconds: Long, elapsedMillis: Long): Boolean {
        if (lastSyncAtSeconds > 0 && nowSeconds - lastSyncAtSeconds in 0L..EXPOSURE_INTERVAL_SECONDS) {
            return false
        }
        val lastEnqueue = lastEnqueuedAtMillis
        if (lastEnqueue != null && elapsedMillis - lastEnqueue < EXPOSURE_INTERVAL_SECONDS * 1_000L) {
            return false
        }
        lastEnqueuedAtMillis = elapsedMillis
        return true
    }
}

private fun AppWidgetProvider.refreshOnExposure(context: Context, intent: Intent) {
    val manager = AppWidgetManager.getInstance(context)
    val boundIds = manager.getAppWidgetIds(ComponentName(context, javaClass))
    val requestedIds = intent.getIntArrayExtra(AppWidgetManager.EXTRA_APPWIDGET_IDS)
    val ids = requestedIds?.filter { it in boundIds }?.toIntArray() ?: boundIds
    if (ids.isEmpty()) return

    if (enqueueRefresh(context, manual = false)) onUpdate(context, manager, ids)
}

private fun enqueueRefresh(context: Context, manual: Boolean): Boolean {
    val store = ConfigStore(context)
    if (!store.loadConfig().hasAnySyncTarget()) return false
    if (!exposureThrottle.shouldEnqueue(
            if (manual) 0L else store.lastSyncAt(),
            System.currentTimeMillis() / 1_000L,
            SystemClock.elapsedRealtime(),
        )
    ) return false
    ManaSyncWorker.enqueueImmediate(context, keepExisting = true)
    return true
}

class ManaWidgetRefreshReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action == ACTION_WIDGET_REFRESH) enqueueRefresh(context, manual = true)
    }
}

class CompactManaWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(context: Context, appWidgetManager: AppWidgetManager, appWidgetIds: IntArray) {
        ManaWidgetUpdater.updateCompact(context, appWidgetManager, appWidgetIds)
    }

    override fun onReceive(context: Context, intent: Intent) {
        super.onReceive(context, intent)
        if (intent.action == ACTION_MIUI_WIDGET_UPDATE) refreshOnExposure(context, intent)
    }
}

class PanoramaManaWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(context: Context, appWidgetManager: AppWidgetManager, appWidgetIds: IntArray) {
        ManaWidgetUpdater.updatePanorama(context, appWidgetManager, appWidgetIds)
    }

    override fun onReceive(context: Context, intent: Intent) {
        super.onReceive(context, intent)
        if (intent.action == ACTION_MIUI_WIDGET_UPDATE) refreshOnExposure(context, intent)
    }
}

object ManaWidgetUpdater {
    fun updateAll(context: Context) {
        val manager = AppWidgetManager.getInstance(context)
        val compactIds = manager.getAppWidgetIds(ComponentName(context, CompactManaWidgetProvider::class.java))
        val panoramaIds = manager.getAppWidgetIds(ComponentName(context, PanoramaManaWidgetProvider::class.java))
        if (compactIds.isEmpty() && panoramaIds.isEmpty()) return
        val data = loadData(context)
        if (compactIds.isNotEmpty()) bindCompact(context, manager, compactIds, data)
        if (panoramaIds.isNotEmpty()) bindPanorama(context, manager, panoramaIds, data)
    }

    private data class WidgetData(
        val snapshot: ManaSnapshot,
        val slots: List<QuotaWindow>,
        val now: Long,
        val footer: String,
        val store: ConfigStore,
        val revision: Long,
    ) {
        fun publish(manager: AppWidgetManager, id: Int, views: RemoteViews) {
            store.withCurrentBinding(revision) { manager.updateAppWidget(id, views) }
        }
    }

    private fun loadData(context: Context): WidgetData {
        val store = ConfigStore(context)
        val config = store.loadConfig()
        val now = System.currentTimeMillis() / 1000L
        val snapshot = store.loadCachedSnapshot()
            ?: if (config.hasAnySyncTarget()) ManaSnapshot() else DemoSnapshotFactory.create(now)
        val pending = store.pending(config).calibrationStatus()
        val footer = when {
            snapshot.isDemo -> "示例预览 · 点击打开配置"
            pending != null -> pending
            store.lastSyncSource() == "none" -> "等待同步"
            else -> "${store.lastSyncSource()} · ${TimeFormatters.formatRelativeAge(store.lastSyncAt(), now)}"
        }
        return WidgetData(snapshot, orderedQuotas(snapshot, store.loadQuotaOrder()), now, footer, store, config.pairingRevision)
    }

    private fun orderedQuotas(
        snapshot: ManaSnapshot,
        customOrder: List<String>,
    ): List<QuotaWindow> {
        val indexMap = customOrder.withIndex().associate { it.value to it.index }
        return snapshot.quotas.sortedWith(
            compareBy<QuotaWindow> { indexMap[it.id] ?: Int.MAX_VALUE }
                .thenBy { it.provider }
                .thenBy { it.durationMinutes }
                .thenBy { it.id }
        )
    }

    private fun severityColor(severity: QuotaSeverity): Int = when (severity) {
        QuotaSeverity.CRITICAL -> Color.parseColor("#FFFF5C7A")
        QuotaSeverity.WARNING -> Color.parseColor("#FFFFB830")
        QuotaSeverity.HEALTHY -> Color.parseColor("#FF38E8FF")
    }

    private fun bindSlot(
        views: RemoteViews,
        labelId: Int,
        pctId: Int,
        barId: Int,
        resetId: Int,
        quota: QuotaWindow?,
        nowEpoch: Long,
    ) {
        if (quota == null || !quota.remainingPercent.isFinite()) {
            views.setTextViewText(labelId, "未绑定窗口")
            views.setTextViewText(pctId, "--%")
            views.setTextColor(pctId, Color.parseColor("#FF7A889E"))
            views.setProgressBar(barId, 100, 0, false)
            views.setTextViewText(resetId, "等待同步")
            return
        }
        val pctInt = quota.remainingPercent.roundToInt().coerceIn(0, 100)
        views.setTextViewText(labelId, quota.label)
        views.setTextViewText(pctId, "${pctInt}%")
        views.setTextColor(pctId, severityColor(quota.severity))
        views.setProgressBar(barId, 100, pctInt, false)
        views.setTextViewText(resetId, "重置 ${TimeFormatters.formatShortCountdown(quota.resetsAt, nowEpoch)}")
    }

    private fun openAppIntent(context: Context): PendingIntent {
        val intent = Intent(context, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        return PendingIntent.getActivity(
            context,
            2001,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    private fun refreshIntent(context: Context, requestCode: Int): PendingIntent {
        val intent = Intent(context, ManaWidgetRefreshReceiver::class.java).apply { action = ACTION_WIDGET_REFRESH }
        return PendingIntent.getBroadcast(
            context,
            requestCode,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    fun updateCompact(context: Context, manager: AppWidgetManager, ids: IntArray) =
        bindCompact(context, manager, ids, loadData(context))

    private fun bindCompact(context: Context, manager: AppWidgetManager, ids: IntArray, data: WidgetData) {
        val (_, slots, now, footer) = data
        for (id in ids) {
            val views = RemoteViews(context.packageName, R.layout.widget_mana_compact)
            views.setOnClickPendingIntent(android.R.id.background, openAppIntent(context))
            views.setOnClickPendingIntent(
                R.id.widget_refresh_btn,
                refreshIntent(context, 2101),
            )
            bindSlot(views, R.id.slot1_label, R.id.slot1_pct, R.id.slot1_bar, R.id.slot1_reset, slots.getOrNull(0), now)
            bindSlot(views, R.id.slot2_label, R.id.slot2_pct, R.id.slot2_bar, R.id.slot2_reset, slots.getOrNull(1), now)
            views.setTextViewText(R.id.widget_footer, footer)
            data.publish(manager, id, views)
        }
    }

    fun updatePanorama(context: Context, manager: AppWidgetManager, ids: IntArray) =
        bindPanorama(context, manager, ids, loadData(context))

    private fun bindPanorama(context: Context, manager: AppWidgetManager, ids: IntArray, data: WidgetData) {
        val (snapshot, slots, now, footer) = data
        val codexBal = snapshot.credits.codexCredits
        val creditCount = snapshot.credits.codexResetCredits.availableCount
        val aiCredits = snapshot.credits.antigravityAiCredits.remainingAmount
        val badgeText = buildString {
            if (codexBal.balance != null || codexBal.unlimited) {
                append("点 ${codexBal.formatShortZh()} · ")
            }
            append("券 $creditCount")
            if (aiCredits != null && aiCredits.isFinite()) append(" · 币 ${aiCredits.roundToInt()}")
        }

        for (id in ids) {
            val views = RemoteViews(context.packageName, R.layout.widget_mana_panorama)
            views.setOnClickPendingIntent(android.R.id.background, openAppIntent(context))
            views.setOnClickPendingIntent(
                R.id.widget_refresh_btn,
                refreshIntent(context, 2102),
            )
            views.setTextViewText(R.id.widget_credits_badge, badgeText)
            bindSlot(views, R.id.p_slot1_label, R.id.p_slot1_pct, R.id.p_slot1_bar, R.id.p_slot1_reset, slots.getOrNull(0), now)
            bindSlot(views, R.id.p_slot2_label, R.id.p_slot2_pct, R.id.p_slot2_bar, R.id.p_slot2_reset, slots.getOrNull(1), now)
            bindSlot(views, R.id.p_slot3_label, R.id.p_slot3_pct, R.id.p_slot3_bar, R.id.p_slot3_reset, slots.getOrNull(2), now)
            bindSlot(views, R.id.p_slot4_label, R.id.p_slot4_pct, R.id.p_slot4_bar, R.id.p_slot4_reset, slots.getOrNull(3), now)
            views.setTextViewText(R.id.widget_footer, footer)
            data.publish(manager, id, views)
        }
    }
}
