package moe.mana.app.notify

import android.os.Build
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import moe.mana.app.data.ConfigStore
import moe.mana.app.data.ManaApiClient
import moe.mana.app.model.ManaEvent
import moe.mana.app.widget.ManaWidgetUpdater

class ManaFirebaseMessagingService : FirebaseMessagingService() {

    override fun onNewToken(token: String) {
        val store = ConfigStore(applicationContext)
        store.saveFcmToken(token)
        val config = store.loadConfig()
        if (config.hasCompanionServer() && config.bearerToken.isNotBlank()) {
            val device = "${Build.MANUFACTURER} ${Build.MODEL}".trim()
            val res = ManaApiClient().registerFcmToken(config, token, device)
            if (res.isSuccess) {
                store.saveFcmRegisteredAt(System.currentTimeMillis() / 1000L)
            }
        }
    }

    override fun onMessageReceived(remoteMessage: RemoteMessage) {
        val store = ConfigStore(applicationContext)
        val now = System.currentTimeMillis() / 1000L
        val data = remoteMessage.data
        val notif = remoteMessage.notification

        val title = data["title"].orEmpty().ifBlank { notif?.title.orEmpty() }.ifBlank { "Mana Moe 通知" }
        val message = data["message"].orEmpty().ifBlank { notif?.body.orEmpty() }
        if (title.isBlank() && message.isBlank()) return

        val eventId = data["event_id"].orEmpty().ifBlank {
            remoteMessage.messageId ?: "fcm:$now:${title.hashCode()}"
        }
        val provider = data["provider"].orEmpty().ifBlank { "system" }
        val kind = data["kind"].orEmpty().ifBlank { "fcm" }
        val priority = data["priority"]?.toIntOrNull() ?: 4
        val createdAt = data["created_at"]?.toLongOrNull() ?: now

        val event = ManaEvent(
            eventId = eventId,
            provider = provider,
            kind = kind,
            priority = priority,
            title = title,
            message = message,
            createdAt = createdAt,
            deliveredNtfy = false,
        )

        ManaNotifier.dispatchUnseenEvents(applicationContext, store, listOf(event))

        // Best-effort lightweight snapshot refresh so home widgets & cached feed stay fresh without keeping app alive.
        val config = store.loadConfig()
        if (config.hasCompanionServer() && config.bearerToken.isNotBlank()) {
            runCatching {
                val outcome = ManaApiClient().syncSnapshot(config, store.loadNtfySince())
                if (outcome.snapshot != null && outcome.rawSnapshotJson != null) {
                    store.saveCachedSnapshot(outcome.rawSnapshotJson, outcome.sourceLabel)
                }
            }
        }
        ManaWidgetUpdater.updateAll(applicationContext)
    }
}
