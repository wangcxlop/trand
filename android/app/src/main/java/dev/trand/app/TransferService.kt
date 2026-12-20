package dev.trand.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import java.util.Locale

/** Runs only while a user-initiated file request is outstanding. */
class TransferService : Service() {
    private val model get() = (application as TrandApp).chat
    private val handler = Handler(Looper.getMainLooper())
    private val notifications by lazy { getSystemService(NotificationManager::class.java)!! }
    private val wake by lazy {
        getSystemService(PowerManager::class.java)!!
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "Trand:transfer")
            .apply { setReferenceCounted(false) }
    }
    private var renewed = 0L
    private var lastTime = 0L
    private var lastBytes = 0L
    private var lastId = 0L

    override fun onBind(intent: Intent?) = null

    override fun onCreate() {
        super.onCreate()
        notifications.createNotificationChannel(
            NotificationChannel(CHANNEL, "文件传输", NotificationManager.IMPORTANCE_LOW)
        )
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        handler.removeCallbacksAndMessages(null)
        val files = model.activeFiles()
        startForeground(ID, notification(files))
        refresh()
        return START_NOT_STICKY
    }

    private fun refresh() {
        val files = model.activeFiles()
        if (files.isEmpty()) {
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
            return
        }
        // Bound each acquisition even if the main thread becomes unresponsive.
        val now = SystemClock.elapsedRealtime()
        if (!wake.isHeld || now - renewed >= 240_000L) {
            wake.acquire(300_000L)
            renewed = now
        }
        notifications.notify(ID, notification(files))
        handler.postDelayed(::refresh, 1000L)
    }

    private fun notification(files: List<Item>): Notification {
        val file = files.firstOrNull()
        val now = SystemClock.elapsedRealtime()
        val bytes = file?.bytes ?: 0L
        val speed = if (file != null && lastId == file.id && now > lastTime && bytes > lastBytes) {
            String.format(Locale.ROOT, " · %.2f MiB/s", (bytes - lastBytes) * 1000.0 / (now - lastTime) / 1048576)
        } else ""
        lastTime = now
        lastId = file?.id ?: 0L
        lastBytes = bytes
        val percent = file?.percent ?: -1
        return Notification.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.stat_sys_upload)
            .setContentTitle(if (files.size > 1) "Trand · ${files.size} 项任务" else "Trand 文件传输")
            .setContentText((file?.status ?: "正在结束") + speed)
            .setProgress(100, percent.coerceAtLeast(0), percent < 0)
            .setOnlyAlertOnce(true)
            .setOngoing(true)
            .setContentIntent(PendingIntent.getActivity(this, 0,
                Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE))
            .build()
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        model.taskRemoved()
    }

    override fun onDestroy() {
        handler.removeCallbacksAndMessages(null)
        if (wake.isHeld) wake.release()
        super.onDestroy()
    }

    companion object {
        private const val ID = 1
        private const val CHANNEL = "transfers"
    }
}
