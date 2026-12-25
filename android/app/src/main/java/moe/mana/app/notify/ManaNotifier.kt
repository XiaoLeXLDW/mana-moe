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

object ManaNotifier {
    const val CHANNEL_CRITICAL = "mana_critical"
    const val CHANNEL_UPDATES = "mana_updates"
    const val CHANNEL_RADAR = "mana_radar"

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

    /**
     * Dispatches only unseen events (deduped by eventId) created within the last 6 hours.
     * Synchronized to prevent concurrent FCM + foreground poll + WorkManager double notifications.
     */
    @Synchronized
    fun dispatchUnseenEvents(context: Context, store: ConfigStore, events: List<ManaEvent>) {
        if (!store.loadConfig().localNotificationsEnabled) return
        if (!hasNotificationPermission(context)) return
        ensureChannels(context)

        val seen = store.loadNotifiedEventIds()
        val cutoff = (System.currentTimeMillis() / 1000L) - 6 * 3600L
        val fresh = events
            .filter { event ->
                event.eventId.isNotBlank() &&
                    event.eventId !in seen &&
                    event.createdAt >= cutoff &&
                    !(event.provider == "radar" && event.priority < 4)
            }
            .sortedBy { it.createdAt }
            .takeLast(5)

        if (fresh.isEmpty()) return

        val openIntent = Intent(context, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        val pendingOpen = PendingIntent.getActivity(
            context,
            1001,
            openIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

        val nm = NotificationManagerCompat.from(context)
        val delivered = mutableListOf<String>()
        for (event in fresh) {
            val channelId = when {
                event.provider == "radar" || event.kind == "radar" -> CHANNEL_RADAR
                event.priority >= 4 -> CHANNEL_CRITICAL
                else -> CHANNEL_UPDATES
            }
            val notif = NotificationCompat.Builder(context, channelId)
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
            try {
                if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
                    ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED
                ) {
                    nm.notify(event.eventId.hashCode(), notif)
                    delivered += event.eventId
                }
            } catch (_: SecurityException) {
                // Ignore if notification permission was revoked concurrently.
            }
        }
        store.recordNotifiedEventIds(delivered)
    }
}
