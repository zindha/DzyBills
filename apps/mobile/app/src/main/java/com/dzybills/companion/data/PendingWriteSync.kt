package com.dzybills.companion.data

import android.content.Context
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import com.dzybills.companion.core.ApiClient
import com.dzybills.companion.core.ApiFailure
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.IOException
import java.util.concurrent.TimeUnit

private const val PERIODIC_WORK = "dzybills-pending-writes"
private const val IMMEDIATE_WORK = "dzybills-pending-writes-now"

/** Schedules the same offline queue retry without requiring the app to stay open. */
object PendingWriteSync {
    private val network = Constraints.Builder()
        .setRequiredNetworkType(NetworkType.CONNECTED)
        .build()

    fun schedule(context: Context) {
        val request = PeriodicWorkRequestBuilder<PendingWriteWorker>(15, TimeUnit.MINUTES)
            .setConstraints(network)
            .build()
        WorkManager.getInstance(context).enqueueUniquePeriodicWork(
            PERIODIC_WORK,
            ExistingPeriodicWorkPolicy.UPDATE,
            request,
        )
    }

    fun requestNow(context: Context) {
        val request = OneTimeWorkRequestBuilder<PendingWriteWorker>()
            .setConstraints(network)
            .build()
        WorkManager.getInstance(context).enqueueUniqueWork(
            IMMEDIATE_WORK,
            ExistingWorkPolicy.REPLACE,
            request,
        )
    }

    fun cancel(context: Context) {
        val manager = WorkManager.getInstance(context)
        manager.cancelUniqueWork(PERIODIC_WORK)
        manager.cancelUniqueWork(IMMEDIATE_WORK)
    }
}

/**
 * Posts queued sales/returns with the same client identities as the in-app sync.
 * Permanent rejections stay queued for operator review; transport errors retry.
 */
class PendingWriteWorker(context: Context, params: WorkerParameters) :
    CoroutineWorker(context, params) {

    override suspend fun doWork(): Result = withContext(Dispatchers.IO) {
        val store = CompanionStore(applicationContext)
        val session = runCatching { store.readSession() }.getOrNull() ?: return@withContext Result.success()
        val pending = runCatching { store.readPendingWrites() }.getOrElse { return@withContext Result.retry() }
        if (pending.isEmpty()) return@withContext Result.success()

        val api = ApiClient(session.baseUrl, session.pin, session.deviceToken)
        var retry = false
        for (write in pending) {
            try {
                val payload = JSONObject(write.payload)
                if (write.kind == "sale") api.createSale(payload) else api.createReturn(payload)
                store.removePendingWrite(write.id)
            } catch (_: IOException) {
                retry = true
                break
            } catch (error: ApiFailure) {
                if (error.rePair) return@withContext Result.failure()
                // A rejected write remains visible for manual correction/discard.
            } catch (_: Exception) {
                // Corrupt or unreadable queued payloads stay for manual review.
            }
        }
        if (retry) Result.retry() else Result.success()
    }
}
