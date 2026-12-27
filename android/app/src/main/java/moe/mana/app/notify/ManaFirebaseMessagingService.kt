package moe.mana.app.notify

import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import moe.mana.app.data.ConfigStore
import moe.mana.app.model.ManaEvent
import moe.mana.app.model.normalizedEventId
import moe.mana.app.sync.ManaSyncWorker
import java.util.UUID

internal fun fcmEventId(businessId: String?, messageId: String?): String =
    normalizedEventId(businessId) ?: "fcm:${normalizedEventId(messageId) ?: UUID.randomUUID()}"

class ManaFirebaseMessagingService : FirebaseMessagingService() {

    override fun onNewToken(token: String) {
        ConfigStore(applicationContext).saveFcmToken(token)
        ManaSyncWorker.enqueueFcmRegistration(applicationContext)
    }

    override fun onMessageReceived(remoteMessage: RemoteMessage) {
        val store = ConfigStore(applicationContext)
        val config = store.loadConfig()
        if (config.primaryBaseUrl.isBlank() || config.bearerToken.isBlank()) return
        ManaSyncWorker.enqueueImmediate(applicationContext, keepExisting = true)

        val now = System.currentTimeMillis() / 1000L
        val data = remoteMessage.data
        val notif = remoteMessage.notification

        val title = data["title"].orEmpty().ifBlank { notif?.title.orEmpty() }
        val message = data["message"].orEmpty().ifBlank { notif?.body.orEmpty() }
        if (title.isBlank() && message.isBlank()) return

        val provider = data["provider"].orEmpty().ifBlank { "system" }
        val kind = data["kind"].orEmpty().ifBlank { "fcm" }
        val priority = data["priority"]?.toIntOrNull() ?: 4
        val createdAt = data["created_at"]?.toLongOrNull() ?: now

        val event = ManaEvent(
            eventId = fcmEventId(data["event_id"], remoteMessage.messageId),
            provider = provider,
            kind = kind,
            priority = priority,
            title = title.ifBlank { "Mana Moe 通知" },
            message = message,
            createdAt = createdAt,
            deliveredNtfy = false,
        )

        ManaNotifier.dispatchUnseenEvents(applicationContext, store, listOf(event), config.pairingRevision)
    }
}
