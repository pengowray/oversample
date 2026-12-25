package com.oversample.app

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.Uri
import android.os.Build
import android.util.AtomicFile
import android.util.Log
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequest
import androidx.work.WorkManager
import androidx.work.Worker
import androidx.work.WorkerParameters
import com.oversample.app.driveupload.DriveUploader
import com.oversample.app.driveupload.OpenRecording
import com.oversample.app.driveupload.QueueStore
import com.oversample.app.driveupload.Recordings
import com.oversample.app.driveupload.Schedule
import com.oversample.app.driveupload.Source
import com.oversample.app.driveupload.UploadQueue
import okhttp3.Dns
import java.io.File
import java.io.FileInputStream
import java.io.FileNotFoundException
import java.io.IOException
import java.nio.ByteBuffer
import java.nio.channels.FileChannel
import java.util.concurrent.Executor
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

private const val TAG = "DriveUpload"
private const val WORK_NAME = "drive-uploads"

/** The wait before the first retry. Each later one is this much longer. */
private const val RETRY_S = 30L

/** After so many retries of the same work, new work goes on. */
private const val MOST_RETRIES = 30

/**
 * Uploads recordings to Google Drive while the app is not open too. WorkManager
 * starts it when there is a network it may use, also after a restart of the
 * phone. What it does is in `driveupload`, which has no Android code.
 */
class DriveUploadWorker(context: Context, params: WorkerParameters) : Worker(context, params) {

    private val run = UploadQueue.Run()

    override fun doWork(): Result {
        val context = applicationContext
        val connectivity = context.getSystemService(ConnectivityManager::class.java)
        // Requests stay on one network, so that they don't go on over mobile data
        // when Wi-Fi ends. WorkManager says which one only if Android's scheduler
        // started the worker, and not when the app's own process did.
        val given = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) network else null
        val through = given ?: connectivity.activeNetwork
        val http = clientFor(through)
        val uploader = DriveUploader(
            DriveUploads.queue(context), run, GoogleAccess(context), AndroidRecordings(context), http,
            onMobileData = { !isWifiOrCable(connectivity, through) },
            log = { Log.i(TAG, it) },
        )
        return try {
            if (!uploader.upload()) {
                Result.success()
            } else if (isStopped || runAttemptCount < MOST_RETRIES) {
                Result.retry()
            } else {
                // WorkManager's waits grow to 5 hours, also when Drive can be reached
                // again meanwhile. New work begins with the short ones.
                DriveUploads.queue(context).goOnLater()
                Result.success()
            }
        } finally {
            http.connectionPool.evictAll()
        }
    }

    override fun onStopped() = DriveUploads.queue(applicationContext).stop(run)

    private fun clientFor(network: Network?) = DriveUploader.client().apply {
        if (network != null) {
            socketFactory(network.socketFactory)
            dns(Dns { network.getAllByName(it).toList() })
        }
    }.build()

    private fun isWifiOrCable(connectivity: ConnectivityManager, network: Network?): Boolean {
        val can = network?.let(connectivity::getNetworkCapabilities) ?: return false
        return can.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ||
            can.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)
    }
}

/** The upload queue of this process. */
object DriveUploads {
    /**
     * Changes to the queue wait for the disk, so the plugins make them here, in
     * the order in which the page asked for them.
     */
    val thread: Executor = Executors.newSingleThreadExecutor()

    private var queue: UploadQueue? = null

    @Synchronized
    fun queue(context: Context): UploadQueue = queue ?: context.applicationContext.let { app ->
        UploadQueue(QueueFile(app.noBackupFilesDir), GoogleAccess(app), UploadWork(app), { Log.i(TAG, it) })
    }.also { queue = it }
}

/** It is in the folder that Android's backup leaves out, because it has the addresses of uploads. */
private class QueueFile(folder: File) : QueueStore {
    private val file = AtomicFile(File(folder, "drive-uploads.json"))
    private val damaged = File(folder, "drive-uploads-damaged.json")

    override fun read(): String? = try {
        String(file.readFully(), Charsets.UTF_8)
    } catch (e: FileNotFoundException) {
        null
    }

    override fun write(text: String) {
        val out = file.startWrite()
        try {
            out.write(text.toByteArray(Charsets.UTF_8))
        } catch (e: IOException) {
            file.failWrite(out)
            throw e
        }
        file.finishWrite(out)
    }

    override fun setAside() {
        file.baseFile.renameTo(damaged)
    }

    override fun deleteSetAside() {
        damaged.delete()
    }
}

private class UploadWork(private val context: Context) : Schedule {

    override fun enqueue(mobileData: Boolean) =
        enqueue(ExistingWorkPolicy.REPLACE, request(mobileData))

    // Appended: in place of the work now, it could also take the place of what
    // the page has enqueued meanwhile.
    override fun enqueueNext(mobileData: Boolean) = enqueue(
        ExistingWorkPolicy.APPEND_OR_REPLACE,
        request(mobileData).setInitialDelay(MOST_RETRIES * RETRY_S, TimeUnit.SECONDS),
    )

    private fun request(mobileData: Boolean) =
        OneTimeWorkRequest.Builder(DriveUploadWorker::class.java)
            .setConstraints(networkFor(mobileData))
            // A run that Android ends after its 10 minutes counts as failed, and
            // exponential waits would soon be hours.
            .setBackoffCriteria(BackoffPolicy.LINEAR, RETRY_S, TimeUnit.SECONDS)

    /**
     * Does not wait until WorkManager has stored the work: the page's next
     * command, which can be a sign-out, would wait too.
     */
    private fun enqueue(policy: ExistingWorkPolicy, request: OneTimeWorkRequest.Builder) {
        val stored = WorkManager.getInstance(context)
            .enqueueUniqueWork(WORK_NAME, policy, request.build()).result
        stored.addListener({
            try {
                stored.get()
            } catch (e: Exception) {
                Log.w(TAG, "work not stored: ${(e.cause ?: e).javaClass.simpleName}")
            }
        }, { it.run() })
    }

    override fun cancel() {
        WorkManager.getInstance(context).cancelUniqueWork(WORK_NAME)
    }

    private fun networkFor(mobileData: Boolean): Constraints {
        val constraints = Constraints.Builder()
        if (mobileData) return constraints.setRequiredNetworkType(NetworkType.CONNECTED).build()
        // `UNMETERED` alone, which is what Android 8 gets, would also take mobile
        // data without a limit, and refuse Wi-Fi with one.
        val wifiOrCable = NetworkRequest.Builder()
            .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .addCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)
            .removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
            .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
            .addTransportType(NetworkCapabilities.TRANSPORT_ETHERNET)
            .build()
        return constraints.setRequiredNetworkRequest(wifiOrCable, NetworkType.UNMETERED).build()
    }
}

private class AndroidRecordings(private val context: Context) : Recordings {
    override fun open(source: Source): OpenRecording {
        val file = when (source.kind) {
            Source.Kind.PATH -> return ChannelRecording(FileInputStream(source.address).channel) {}
            Source.Kind.SHARED ->
                context.contentResolver.openFileDescriptor(Uri.parse(source.address), "r")
                    ?: throw FileNotFoundException()
        }
        return ChannelRecording(FileInputStream(file.fileDescriptor).channel) { file.close() }
    }
}

private class ChannelRecording(
    private val channel: FileChannel,
    private val alsoClose: () -> Unit,
) : OpenRecording {
    override val size: Long = channel.size()

    override fun read(position: Long, into: ByteArray, count: Int): Int =
        channel.read(ByteBuffer.wrap(into, 0, count), position)

    override fun close() {
        channel.close()
        alsoClose()
    }
}
