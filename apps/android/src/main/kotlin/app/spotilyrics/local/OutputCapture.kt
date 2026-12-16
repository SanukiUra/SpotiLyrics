package app.spotilyrics.local

import android.Manifest
import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioPlaybackCaptureConfiguration
import android.media.AudioRecord
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

// AudioPlaybackCapture requires RECORD_AUDIO permission. This service only
// uses the projection playback mix. It never opens an input audio source.
class OutputCapture : Service() {
    companion object {
        var changed: ((Boolean) -> Unit)? = null
        var active = false
            private set
    }

    private val listening = AtomicBoolean()
    private var projection: MediaProjection? = null
    private var audio: AudioRecord? = null
    private var reader: Thread? = null
    private val callback =
        object : MediaProjection.Callback() {
            override fun onStop() {
                stopSelf()
            }
        }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == "stop" || intent == null) {
            stopSelf()
            return START_NOT_STICKY
        }
        if (listening.get()) return START_NOT_STICKY
        val id = "playback-pulse"
        val notifications = getSystemService(NotificationManager::class.java)
        notifications.createNotificationChannel(
            NotificationChannel(id, "系统低音律动", NotificationManager.IMPORTANCE_LOW)
        )
        val stop =
            PendingIntent.getService(
                this,
                0,
                Intent(this, OutputCapture::class.java).setAction("stop"),
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
        val note =
            Notification.Builder(this, id)
                .setContentTitle("SpotiLyrics · 系统低音律动")
                .setContentText("正在本机分析播放音频，点击停止")
                .setContentIntent(stop)
                .setSmallIcon(R.drawable.ic_lyrics)
                .setOngoing(true)
                .build()
        runCatching {
                startForeground(77, note, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)
                check(
                    checkSelfPermission(Manifest.permission.RECORD_AUDIO) ==
                        PackageManager.PERMISSION_GRANTED
                )
                @Suppress("DEPRECATION")
                val data =
                    if (Build.VERSION.SDK_INT >= 33)
                        intent.getParcelableExtra("capture", Intent::class.java)
                    else intent.getParcelableExtra<Intent>("capture")
                val token =
                    getSystemService(MediaProjectionManager::class.java)
                        .getMediaProjection(Activity.RESULT_OK, requireNotNull(data))
                        ?: error("Projection not available")
                projection = token
                token.registerCallback(callback, Handler(Looper.getMainLooper()))
                val mix =
                    AudioPlaybackCaptureConfiguration.Builder(token)
                        .addMatchingUsage(AudioAttributes.USAGE_MEDIA)
                        .addMatchingUsage(AudioAttributes.USAGE_GAME)
                        .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN)
                        .build()
                val format =
                    AudioFormat.Builder()
                        .setSampleRate(48000)
                        .setChannelMask(AudioFormat.CHANNEL_IN_MONO)
                        .setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
                        .build()
                val minimum =
                    AudioRecord.getMinBufferSize(
                        48000,
                        AudioFormat.CHANNEL_IN_MONO,
                        AudioFormat.ENCODING_PCM_FLOAT,
                    )
                val record =
                    AudioRecord.Builder()
                        .setAudioFormat(format)
                        .setAudioPlaybackCaptureConfig(mix)
                        .setBufferSizeInBytes(maxOf(minimum * 2, 16384))
                        .build()
                audio = record
                record.startRecording()
                check(record.recordingState == AudioRecord.RECORDSTATE_RECORDING)
                listening.set(true)
                active = true
                changed?.invoke(true)
                reader =
                    thread(name = "Playback mix") {
                        val buffer = FloatArray(1024)
                        try {
                            while (listening.get()) {
                                val n =
                                    record.read(buffer, 0, buffer.size, AudioRecord.READ_BLOCKING)
                                if (n <= 0) break
                                Native.samples(buffer, n, 48000, System.nanoTime())
                            }
                        } finally {
                            if (listening.get()) stopSelf()
                        }
                    }
            }
            .onFailure { stopSelf() }
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        listening.set(false)
        runCatching { audio?.stop() }
        reader?.join(1000)
        audio?.release()
        audio = null
        projection?.unregisterCallback(callback)
        projection?.stop()
        projection = null
        active = false
        changed?.invoke(false)
        stopForeground(STOP_FOREGROUND_REMOVE)
        super.onDestroy()
    }
}
