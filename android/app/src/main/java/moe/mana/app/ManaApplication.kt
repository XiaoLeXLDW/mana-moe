package moe.mana.app

import android.app.Application
import moe.mana.app.data.ConfigStore
import moe.mana.app.notify.ManaNotifier
import moe.mana.app.sync.ManaSyncWorker

class ManaApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        ManaNotifier.ensureChannels(this)
        val store = ConfigStore(this)
        store.clientId()
        val config = store.loadConfig()
        if (config.hasAnySyncTarget()) {
            ManaSyncWorker.schedulePeriodic(this, config.backgroundSyncMinutes)
        } else {
            ManaSyncWorker.cancelPeriodic(this)
        }
    }
}
