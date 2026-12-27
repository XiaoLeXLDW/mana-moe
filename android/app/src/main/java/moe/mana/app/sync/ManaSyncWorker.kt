package moe.mana.app.sync

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import androidx.work.BackoffPolicy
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
import moe.mana.app.BuildConfig
import moe.mana.app.data.ConfigStore
import moe.mana.app.data.ManaRepository
import moe.mana.app.data.isRetryable
import moe.mana.app.widget.ManaWidgetUpdater
import java.util.concurrent.TimeUnit

// WorkManager starts at zero and resets the counter for each periodic run.
internal fun shouldRetrySync(retryable: Boolean, runAttemptCount: Int): Boolean =
    retryable && runAttemptCount < 3

class ManaSyncWorker(
    appContext: Context,
    params: WorkerParameters,
) : CoroutineWorker(appContext, params) {

    override suspend fun doWork(): Result = withContext(Dispatchers.IO) {
        val store = ConfigStore(applicationContext)
        val config = store.loadConfig()
        if (!config.hasAnySyncTarget()) {
            store.withCurrentBinding(config.pairingRevision) {
                if (!store.loadConfig().hasAnySyncTarget()) cancelPeriodic(applicationContext)
                ManaWidgetUpdater.updateAll(applicationContext)
            }
            return@withContext Result.success()
        }
        val outcome = ManaRepository(applicationContext).sync(config)
        when {
            shouldRetrySync(outcome.retryable, runAttemptCount) -> Result.retry()
            outcome.retryable -> Result.failure()
            else -> Result.success()
        }
    }

    companion object {
        private const val PERIODIC_WORK_NAME = "mana_moe_periodic_sync"
        private const val IMMEDIATE_WORK_NAME = "mana_moe_immediate_sync"
        private const val FCM_WORK_NAME = "mana_moe_fcm_registration"
        private val connected = Constraints.Builder()
            .setRequiredNetworkType(NetworkType.CONNECTED)
            .build()

        fun schedulePeriodic(context: Context, intervalMinutes: Int) {
            val mins = intervalMinutes.coerceIn(15, 120).toLong()
            val req = PeriodicWorkRequestBuilder<ManaSyncWorker>(mins, TimeUnit.MINUTES)
                .setConstraints(connected)
                .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 30, TimeUnit.SECONDS)
                .build()
            WorkManager.getInstance(context).enqueueUniquePeriodicWork(
                PERIODIC_WORK_NAME,
                ExistingPeriodicWorkPolicy.UPDATE,
                req,
            )
        }

        fun cancelPeriodic(context: Context) {
            WorkManager.getInstance(context).cancelUniqueWork(PERIODIC_WORK_NAME)
        }

        fun enqueueImmediate(context: Context, keepExisting: Boolean = false) {
            val req = OneTimeWorkRequestBuilder<ManaSyncWorker>()
                .setConstraints(connected)
                .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 30, TimeUnit.SECONDS)
                .build()
            WorkManager.getInstance(context).enqueueUniqueWork(
                IMMEDIATE_WORK_NAME,
                if (keepExisting) ExistingWorkPolicy.KEEP else ExistingWorkPolicy.REPLACE,
                req,
            )
        }

        fun enqueueFcmRegistration(context: Context) {
            if (!BuildConfig.FCM_CONFIGURED) return
            val req = OneTimeWorkRequestBuilder<ManaFcmRegistrationWorker>()
                .setConstraints(connected)
                .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, 30, TimeUnit.SECONDS)
                .build()
            WorkManager.getInstance(context).enqueueUniqueWork(FCM_WORK_NAME, ExistingWorkPolicy.REPLACE, req)
        }
    }
}

class ManaFcmRegistrationWorker(
    appContext: Context,
    params: WorkerParameters,
) : CoroutineWorker(appContext, params) {
    override suspend fun doWork(): Result = withContext(Dispatchers.IO) {
        if (!BuildConfig.FCM_CONFIGURED) return@withContext Result.success()
        // Read the latest token at execution time. Never put credentials in WorkManager's database.
        val store = ConfigStore(applicationContext)
        val config = store.loadConfig()
        val token = store.loadFcmToken()
        if (config.primaryBaseUrl.isBlank() || config.bearerToken.isBlank() || token.isBlank()) {
            return@withContext Result.success()
        }
        val error = ManaRepository(applicationContext).registerFcm(config, token).exceptionOrNull()
        when {
            error == null || token != store.loadFcmToken() || !store.isCurrent(config.pairingRevision) -> Result.success()
            shouldRetrySync(error.isRetryable(), runAttemptCount) -> Result.retry()
            else -> Result.failure()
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
            } else {
                ManaSyncWorker.cancelPeriodic(context)
            }
            ManaWidgetUpdater.updateAll(context)
        }
    }
}
