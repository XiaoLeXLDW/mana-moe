package moe.mana.app.notify

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import moe.mana.app.MainActivity
import moe.mana.app.R
import moe.mana.app.data.ConfigStore
import moe.mana.app.model.ManaEvent

internal data class NotificationDelivery(val deliveredIds: Set<String>, val ntfySince: Long?)

object ManaNotifier {
    const val CHANNEL_CRITICAL = "mana_critical"
    const val CHANNEL_UPDATES = "mana_updates"
    const val CHANNEL_RADAR = "mana_radar"
    private const val FIXED_ID = 1
    private const val MAX_INDIVIDUAL = 5

    fun ensureChannels(context: Context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val manager = context.getSystemService(NotificationManager::class.java) ?: return
        val channels = listOf(
            NotificationChannel(
                CHANNEL_CRITICAL,
                "低额度与紧急到期",
                NotificationManager.IMPORTANCE_HIGH,
            ).apply {
                description = "剩余 ≤20%、归零、或重置券即将到期等高优先提醒"
            },
            NotificationChannel(
                CHANNEL_UPDATES,
                "蓝条变动与回蓝重置",
                NotificationManager.IMPORTANCE_DEFAULT,
            ).apply {
                description = "常规额度下降、重置恢复、重置时间变更与发现可用重置券"
            },
            NotificationChannel(
                CHANNEL_RADAR,
                "Codex 重要雷达预警",
                NotificationManager.IMPORTANCE_DEFAULT,
            ).apply {
                description = "仅推送重要雷达情报：站方重置台账、发卡补偿与服务故障通报"
            },
        )
        channels.forEach { manager.createNotificationChannel(it) }
    }

    fun hasNotificationPermission(context: Context): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return true
        return ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.POST_NOTIFICATIONS,
        ) == PackageManager.PERMISSION_GRANTED
    }

    private fun channelFor(event: ManaEvent): String = when {
        event.provider == "radar" || event.kind == "radar" -> CHANNEL_RADAR
        event.priority >= 4 -> CHANNEL_CRITICAL
        else -> CHANNEL_UPDATES
    }

    internal fun deliverUnseen(
        events: List<ManaEvent>,
        seen: Set<String>,
        now: Long,
        post: (ManaEvent) -> Boolean,
    ): NotificationDelivery {
        val eligible = events
            .filter { event ->
                event.eventId.isNotBlank() &&
                    event.createdAt >= now - 6 * 3600L &&
                    !(channelFor(event) == CHANNEL_RADAR && event.priority < 4)
            }
            .sortedBy { it.createdAt }
        val pending = eligible.filterNot { it.eventId in seen }.distinctBy { it.eventId }
        val batches = if (pending.size > MAX_INDIVIDUAL) {
            pending.groupBy(::channelFor).values
        } else {
            pending.map { listOf(it) }
        }
        val delivered = mutableSetOf<String>()
        for (batch in batches) {
            val latest = batch.last()
            val notification = if (batch.size == 1) latest else latest.copy(
                title = "Mana Moe · ${batch.size} 条提醒",
                message = batch.asReversed().joinToString("\n", limit = MAX_INDIVIDUAL, truncated = "…") {
                    "${it.title} ${it.message.lineSequence().firstOrNull().orEmpty()}".trim()
                },
            )
            if (post(notification)) batch.mapTo(delivered) { it.eventId }
        }
        // Never skip a failed post. Replay the boundary second for late arrivals, even with exclusive since.
        val lastConfirmed = eligible.asSequence()
            .takeWhile { it.eventId in seen || it.eventId in delivered }
            .lastOrNull()
        return NotificationDelivery(delivered, lastConfirmed?.createdAt?.coerceAtMost(now)?.minus(1L))
    }

    fun dispatchUnseenEvents(
        context: Context,
        store: ConfigStore,
        events: List<ManaEvent>,
        revision: Long,
        ntfy: Boolean = false,
    ) {
        if (events.isEmpty()) return
        // FCM, foreground polling and both workers share the same binding lock and ID history.
        store.withCurrentBinding(revision) {
            val config = store.loadConfig()
            if (ntfy && !config.hasNtfyDirect()) return@withCurrentBinding
            if (!config.localNotificationsEnabled || !hasNotificationPermission(context)) return@withCurrentBinding
            val nm = NotificationManagerCompat.from(context)
            if (!nm.areNotificationsEnabled()) return@withCurrentBinding
            val pendingOpen by lazy {
                ensureChannels(context)
                val openIntent = Intent(context, MainActivity::class.java).apply {
                    flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP
                }
                PendingIntent.getActivity(
                    context,
                    1001,
                    openIntent,
                    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
                )
            }
            val delivery = deliverUnseen(events, store.loadNotifiedEventIds(), System.currentTimeMillis() / 1000L) { event ->
                try {
                    postNotification(context, nm, pendingOpen, event)
                } catch (_: RuntimeException) {
                    // Permission may be revoked or the system may reject this channel's notification.
                    false
                }
            }
            if (!store.recordNotifiedEventIds(delivery.deliveredIds)) return@withCurrentBinding
            val since = delivery.ntfySince
            if (ntfy && since != null && since > store.loadNtfySince()) store.saveNtfySince(since)
        }
    }

    private fun postNotification(
        context: Context,
        nm: NotificationManagerCompat,
        pendingOpen: PendingIntent,
        event: ManaEvent,
    ): Boolean {
        val channelId = channelFor(event)
        if (nm.getNotificationChannel(channelId)?.importance == NotificationManager.IMPORTANCE_NONE) return false
        val notification = NotificationCompat.Builder(context, channelId)
            .setSmallIcon(R.drawable.ic_launcher_monochrome)
            .setContentTitle(event.title)
            .setContentText(event.message.lineSequence().firstOrNull() ?: event.message)
            .setStyle(NotificationCompat.BigTextStyle().bigText(event.message))
            .setPriority(
                when {
                    event.priority >= 4 -> NotificationCompat.PRIORITY_HIGH
                    event.provider == "radar" -> NotificationCompat.PRIORITY_LOW
                    else -> NotificationCompat.PRIORITY_DEFAULT
                }
            )
            .setContentIntent(pendingOpen)
            .setAutoCancel(true)
            .build()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) return false
        nm.notify(event.eventId, FIXED_ID, notification)
        return true
    }
}
