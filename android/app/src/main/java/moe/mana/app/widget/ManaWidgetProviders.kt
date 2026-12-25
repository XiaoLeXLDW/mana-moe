package moe.mana.app.widget

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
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

    onUpdate(context, manager, ids)
    if (exposureThrottle.shouldEnqueue(
            ConfigStore(context).lastSyncAt(),
            System.currentTimeMillis() / 1_000L,
            SystemClock.elapsedRealtime(),
        )
    ) {
        ManaSyncWorker.enqueueImmediate(context, keepExisting = true)
    }
}

class CompactManaWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(context: Context, appWidgetManager: AppWidgetManager, appWidgetIds: IntArray) {
        ManaWidgetUpdater.updateCompact(context, appWidgetManager, appWidgetIds)
    }

    override fun onReceive(context: Context, intent: Intent) {
        super.onReceive(context, intent)
        when (intent.action) {
            ACTION_MIUI_WIDGET_UPDATE -> refreshOnExposure(context, intent)
            ACTION_WIDGET_REFRESH -> {
                ManaSyncWorker.enqueueImmediate(context)
                ManaWidgetUpdater.updateAll(context)
            }
        }
    }
}

class PanoramaManaWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(context: Context, appWidgetManager: AppWidgetManager, appWidgetIds: IntArray) {
        ManaWidgetUpdater.updatePanorama(context, appWidgetManager, appWidgetIds)
    }

    override fun onReceive(context: Context, intent: Intent) {
        super.onReceive(context, intent)
        when (intent.action) {
            ACTION_MIUI_WIDGET_UPDATE -> refreshOnExposure(context, intent)
            ACTION_WIDGET_REFRESH -> {
                ManaSyncWorker.enqueueImmediate(context)
                ManaWidgetUpdater.updateAll(context)
            }
        }
    }
}

object ManaWidgetUpdater {
    fun updateAll(context: Context) {
        val manager = AppWidgetManager.getInstance(context)
        val compactIds = manager.getAppWidgetIds(ComponentName(context, CompactManaWidgetProvider::class.java))
        if (compactIds.isNotEmpty()) updateCompact(context, manager, compactIds)
        val panoramaIds = manager.getAppWidgetIds(ComponentName(context, PanoramaManaWidgetProvider::class.java))
        if (panoramaIds.isNotEmpty()) updatePanorama(context, manager, panoramaIds)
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
        if (quota == null) {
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

    private fun refreshIntent(context: Context, providerClass: Class<*>, requestCode: Int): PendingIntent {
        val intent = Intent(context, providerClass).apply { action = ACTION_WIDGET_REFRESH }
        return PendingIntent.getBroadcast(
            context,
            requestCode,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    fun updateCompact(context: Context, manager: AppWidgetManager, ids: IntArray) {
        val store = ConfigStore(context)
        val now = System.currentTimeMillis() / 1000L
        val snapshot = store.loadCachedSnapshot() ?: DemoSnapshotFactory.create(now)
        val slots = orderedQuotas(snapshot, store.loadQuotaOrder())
        val footer = if (snapshot.isDemo) {
            "示例预览 · 点击打开配置"
        } else {
            "${store.lastSyncSource()} · ${TimeFormatters.formatRelativeAge(store.lastSyncAt(), now)}"
        }

        for (id in ids) {
            val views = RemoteViews(context.packageName, R.layout.widget_mana_compact)
            views.setOnClickPendingIntent(android.R.id.background, openAppIntent(context))
            views.setOnClickPendingIntent(
                R.id.widget_refresh_btn,
                refreshIntent(context, CompactManaWidgetProvider::class.java, 2101),
            )
            bindSlot(views, R.id.slot1_label, R.id.slot1_pct, R.id.slot1_bar, R.id.slot1_reset, slots.getOrNull(0), now)
            bindSlot(views, R.id.slot2_label, R.id.slot2_pct, R.id.slot2_bar, R.id.slot2_reset, slots.getOrNull(1), now)
            views.setTextViewText(R.id.widget_footer, footer)
            manager.updateAppWidget(id, views)
        }
    }

    fun updatePanorama(context: Context, manager: AppWidgetManager, ids: IntArray) {
        val store = ConfigStore(context)
        val now = System.currentTimeMillis() / 1000L
        val snapshot = store.loadCachedSnapshot() ?: DemoSnapshotFactory.create(now)
        val slots = orderedQuotas(snapshot, store.loadQuotaOrder())
        val codexBal = snapshot.credits.codexCredits
        val creditCount = snapshot.credits.codexResetCredits.availableCount
        val aiCredits = snapshot.credits.antigravityAiCredits.remainingAmount
        val badgeText = buildString {
            if (codexBal.balance != null || codexBal.unlimited) {
                append("点 ${codexBal.formatShortZh()} · ")
            }
            append("券 $creditCount")
            if (aiCredits != null) append(" · 币 ${aiCredits.roundToInt()}")
        }
        val footer = if (snapshot.isDemo) {
            "示例预览 · 点击打开配置 PC 伴侣或 ntfy"
        } else {
            "同步：${store.lastSyncSource()} · ${TimeFormatters.formatRelativeAge(store.lastSyncAt(), now)}"
        }

        for (id in ids) {
            val views = RemoteViews(context.packageName, R.layout.widget_mana_panorama)
            views.setOnClickPendingIntent(android.R.id.background, openAppIntent(context))
            views.setOnClickPendingIntent(
                R.id.widget_refresh_btn,
                refreshIntent(context, PanoramaManaWidgetProvider::class.java, 2102),
            )
            views.setTextViewText(R.id.widget_credits_badge, badgeText)
            bindSlot(views, R.id.p_slot1_label, R.id.p_slot1_pct, R.id.p_slot1_bar, R.id.p_slot1_reset, slots.getOrNull(0), now)
            bindSlot(views, R.id.p_slot2_label, R.id.p_slot2_pct, R.id.p_slot2_bar, R.id.p_slot2_reset, slots.getOrNull(1), now)
            bindSlot(views, R.id.p_slot3_label, R.id.p_slot3_pct, R.id.p_slot3_bar, R.id.p_slot3_reset, slots.getOrNull(2), now)
            bindSlot(views, R.id.p_slot4_label, R.id.p_slot4_pct, R.id.p_slot4_bar, R.id.p_slot4_reset, slots.getOrNull(3), now)
            views.setTextViewText(R.id.widget_footer, footer)
            manager.updateAppWidget(id, views)
        }
    }
}
