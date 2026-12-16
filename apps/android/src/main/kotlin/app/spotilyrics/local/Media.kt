package app.spotilyrics.local

import android.app.NotificationManager
import android.content.ComponentName
import android.content.Context
import android.graphics.Bitmap
import android.media.MediaMetadata
import android.media.session.MediaController
import android.media.session.MediaSessionManager
import android.media.session.PlaybackState
import android.net.Uri
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import android.service.notification.NotificationListenerService
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean
import org.json.JSONArray
import org.json.JSONObject

// Used only as the permission component required by MediaSessionManager.
// Notification payloads are never read by the app.
class SessionAccess : NotificationListenerService()

internal class LocalMedia(context: Context, private val warning: (String) -> Unit) : AutoCloseable {
    private val app = context.applicationContext
    private val access = ComponentName(app, SessionAccess::class.java)
    private val manager = app.getSystemService(MediaSessionManager::class.java)
    private val worker = HandlerThread("Local media").apply { start() }
    private val handler = Handler(worker.looper)
    private val running = AtomicBoolean()
    private val artwork = hashMapOf<String, Pair<String, String?>>()
    private val pulse =
        object : Runnable {
            override fun run() {
                if (!running.get()) return
                val rows = JSONArray()
                var granted = authorized()
                if (granted) {
                    try {
                        for (controller in manager.getActiveSessions(access)) {
                            runCatching { snapshot(controller) }.getOrNull()?.let { rows.put(it) }
                        }
                    } catch (_: SecurityException) {
                        granted = false
                    } catch (_: RuntimeException) {
                        // The service can go away between sessions. Re-read on the next tick.
                    }
                }
                if (running.get()) {
                    Native.sessions(granted, rows.toString())
                    handler.postDelayed(this, 400)
                }
            }
        }

    fun authorized(): Boolean =
        app.getSystemService(NotificationManager::class.java)
            .isNotificationListenerAccessGranted(access)

    fun watch(on: Boolean) {
        if (on == running.getAndSet(on)) return
        handler.removeCallbacks(pulse)
        if (on) handler.post(pulse) else Native.sessions(false, "[]")
    }

    private fun identity(p: MediaController, m: MediaMetadata): String =
        listOf(
                p.packageName,
                m.getString(MediaMetadata.METADATA_KEY_MEDIA_ID),
                m.getString(MediaMetadata.METADATA_KEY_TITLE),
                m.getString(MediaMetadata.METADATA_KEY_ARTIST),
                m.getString(MediaMetadata.METADATA_KEY_ALBUM),
                m.getLong(MediaMetadata.METADATA_KEY_DURATION),
            )
            .joinToString("\u001f")

    private fun cover(p: MediaController, m: MediaMetadata, id: String): String? {
        artwork[p.packageName]?.let { if (it.first == id && it.second != null) return it.second }
        val image =
            sequenceOf(
                    MediaMetadata.METADATA_KEY_ALBUM_ART,
                    MediaMetadata.METADATA_KEY_ART,
                    MediaMetadata.METADATA_KEY_DISPLAY_ICON,
                )
                .mapNotNull { m.getBitmap(it) }
                .firstOrNull()
        val uri =
            sequenceOf(
                    MediaMetadata.METADATA_KEY_ALBUM_ART_URI,
                    MediaMetadata.METADATA_KEY_ART_URI,
                    MediaMetadata.METADATA_KEY_DISPLAY_ICON_URI,
                )
                .mapNotNull { m.getString(it) }
                .firstOrNull()
        val file = File(app.cacheDir, "art-${p.packageName.hashCode()}.jpg")
        val data =
            when {
                image != null ->
                    runCatching {
                            file.outputStream().use {
                                require(image.compress(Bitmap.CompressFormat.JPEG, 93, it))
                            }
                            Uri.fromFile(file).toString()
                        }
                        .getOrNull()
                uri?.startsWith("content://") == true ->
                    runCatching {
                            app.contentResolver.openInputStream(Uri.parse(uri))!!.use { input ->
                                file.outputStream().use { out ->
                                    val buffer = ByteArray(16384)
                                    var count = 0
                                    while (true) {
                                        val size = input.read(buffer)
                                        if (size < 0) break
                                        count += size
                                        require(count <= 10485760)
                                        out.write(buffer, 0, size)
                                    }
                                }
                            }
                            Uri.fromFile(file).toString()
                        }
                        .getOrNull()
                uri?.startsWith("https://") == true -> uri
                else -> null
            }
        artwork[p.packageName] = id to data
        return data
    }

    private fun snapshot(p: MediaController): JSONObject? {
        val m = p.metadata ?: return null
        val state = p.playbackState ?: return null
        val id = identity(p, m)
        val playing = state.state == PlaybackState.STATE_PLAYING
        val now = SystemClock.elapsedRealtime()
        val delta =
            if (playing && state.lastPositionUpdateTime in 1..now)
                ((now - state.lastPositionUpdateTime) * state.playbackSpeed.toDouble()).toLong()
            else 0L
        val artist =
            m.getString(MediaMetadata.METADATA_KEY_ARTIST)
                ?: m.getString(MediaMetadata.METADATA_KEY_ALBUM_ARTIST).orEmpty()
        val duration = m.getLong(MediaMetadata.METADATA_KEY_DURATION)
        return JSONObject()
            .put("id", id)
            .put("player", p.packageName)
            .put(
                "title",
                m.getString(MediaMetadata.METADATA_KEY_TITLE)
                    ?: m.description.title?.toString().orEmpty(),
            )
            .put("album", m.getString(MediaMetadata.METADATA_KEY_ALBUM).orEmpty())
            .put(
                "artists",
                JSONArray(artist.split(" / ", "、").map(String::trim).filter(String::isNotEmpty)),
            )
            .put("position", (state.position.coerceAtLeast(0) + delta).coerceAtLeast(0))
            .put("duration", duration.takeIf { it > 0 })
            .put("rate", state.playbackSpeed.toDouble())
            .put("artwork", cover(p, m, id))
            .put("actions", state.actions)
            .put("playing", playing)
    }

    fun send(request: JSONObject) =
        handler.post {
            runCatching {
                    val c =
                        manager.getActiveSessions(access).firstOrNull { p ->
                            p.packageName == request.getString("player") &&
                                p.metadata?.let { identity(p, it) } == request.getString("id")
                        } ?: return@post warning("当前曲目已切换")
                    val actions = c.playbackState?.actions ?: 0
                    fun allow(bit: Long) {
                        check((actions and bit) != 0L)
                    }
                    val controls = c.transportControls
                    when (request.getString("op")) {
                        "play" -> {
                            allow(PlaybackState.ACTION_PLAY or PlaybackState.ACTION_PLAY_PAUSE)
                            controls.play()
                        }
                        "pause" -> {
                            allow(PlaybackState.ACTION_PAUSE or PlaybackState.ACTION_PLAY_PAUSE)
                            controls.pause()
                        }
                        "next" -> {
                            allow(PlaybackState.ACTION_SKIP_TO_NEXT)
                            controls.skipToNext()
                        }
                        "previous" -> {
                            allow(PlaybackState.ACTION_SKIP_TO_PREVIOUS)
                            controls.skipToPrevious()
                        }
                        "seek" -> {
                            allow(PlaybackState.ACTION_SEEK_TO)
                            controls.seekTo(request.getLong("ms"))
                        }
                    }
                    handler.removeCallbacks(pulse)
                    handler.postDelayed(pulse, 75)
                }
                .onFailure { warning("播放器控制不可用") }
        }

    override fun close() {
        watch(false)
        worker.quitSafely()
    }
}
