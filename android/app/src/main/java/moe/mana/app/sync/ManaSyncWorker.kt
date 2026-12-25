package moe.mana.app.sync

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import moe.mana.app.data.ConfigStore
import moe.mana.app.data.ManaApiClient
import moe.mana.app.notify.ManaNotifier
import moe.mana.app.widget.ManaWidgetUpdater
import java.util.concurrent.TimeUnit

class ManaSyncWorker(
    appContext: Context,
    params: WorkerParameters,
) : CoroutineWorker(appContext, params) {

    override suspend fun doWork(): Result = withContext(Dispatchers.IO) {
        val store = ConfigStore(applicationContext)
        val config = store.loadConfig()
        if (!config.hasAnySyncTarget()) {
            ManaWidgetUpdater.updateAll(applicationContext)
            return@withContext Result.success()
        }
        val api = ManaApiClient()
        val outcome = api.syncSnapshot(config, store.loadNtfySince())
        if (outcome.snapshot != null && outcome.rawSnapshotJson != null) {
            store.saveCachedSnapshot(outcome.rawSnapshotJson, outcome.sourceLabel)
            ManaNotifier.dispatchUnseenEvents(applicationContext, store, outcome.snapshot.recentEvents)
        } else if (outcome.fallbackNtfyEvents.isNotEmpty()) {
            val latestTs = outcome.fallbackNtfyEvents.maxOf { it.createdAt }
            if (latestTs > 0L) store.saveNtfySince(latestTs)
            ManaNotifier.dispatchUnseenEvents(applicationContext, store, outcome.fallbackNtfyEvents)
        }
        ManaWidgetUpdater.updateAll(applicationContext)
        Result.success()
    }

    companion object {
        private const val PERIODIC_WORK_NAME = "mana_moe_periodic_sync"
        private const val IMMEDIATE_WORK_NAME = "mana_moe_immediate_sync"

        fun schedulePeriodic(context: Context, intervalMinutes: Int) {
            val mins = intervalMinutes.coerceIn(15, 120).toLong()
            val req = PeriodicWorkRequestBuilder<ManaSyncWorker>(mins, TimeUnit.MINUTES)
                .setConstraints(
                    Constraints.Builder()
                        .setRequiredNetworkType(NetworkType.CONNECTED)
                        .build()
                )
                .build()
            WorkManager.getInstance(context).enqueueUniquePeriodicWork(
                PERIODIC_WORK_NAME,
                ExistingPeriodicWorkPolicy.UPDATE,
                req,
            )
        }

        fun enqueueImmediate(context: Context, keepExisting: Boolean = false) {
            val req = OneTimeWorkRequestBuilder<ManaSyncWorker>().build()
            WorkManager.getInstance(context).enqueueUniqueWork(
                IMMEDIATE_WORK_NAME,
                if (keepExisting) ExistingWorkPolicy.KEEP else ExistingWorkPolicy.REPLACE,
                req,
            )
        }
    }
}

class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action == Intent.ACTION_BOOT_COMPLETED) {
            val config = ConfigStore(context).loadConfig()
            if (config.hasAnySyncTarget()) {
                ManaSyncWorker.schedulePeriodic(context, config.backgroundSyncMinutes)
                ManaSyncWorker.enqueueImmediate(context)
            }
            ManaWidgetUpdater.updateAll(context)
        }
    }
}
