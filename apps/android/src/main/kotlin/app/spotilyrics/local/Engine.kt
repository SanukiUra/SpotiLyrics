package app.spotilyrics.local

import android.content.Context
import android.graphics.PixelFormat
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.view.Choreographer
import android.view.MotionEvent
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import java.util.concurrent.CountDownLatch
import java.util.concurrent.atomic.AtomicBoolean
import org.json.JSONArray
import org.json.JSONObject

internal object Native {
    init {
        System.loadLibrary("spotilyrics_android")
    }

    external fun dispatch(payload: String, surface: Surface?): String?

    external fun sessions(granted: Boolean, data: String)

    external fun samples(pcm: FloatArray, count: Int, sampleRate: Int, endNanos: Long)
}

internal fun event(type: String, vararg data: Pair<String, Any>): JSONObject =
    JSONObject().put("type", type).also { obj -> data.forEach { (k, v) -> obj.put(k, v) } }

internal class Engine(private val receive: (JSONObject) -> Unit) :
    AutoCloseable, Choreographer.FrameCallback {
    private val thread = HandlerThread("SpotiLyrics renderer").apply { start() }
    private val gpu = Handler(thread.looper)
    private val main = Handler(Looper.getMainLooper())
    private val clock = Choreographer.getInstance()
    private val queued = AtomicBoolean()
    private var active = false
    @Volatile private var closed = false

    private fun dispatch(payload: String, surface: Surface? = null) {
        val reply = Native.dispatch(payload, surface) ?: return
        val items = JSONArray(reply)
        main.post { if (!closed) for (i in 0 until items.length()) receive(items.getJSONObject(i)) }
    }

    fun submit(msg: JSONObject, surface: Surface? = null) {
        if (!closed) gpu.post { dispatch(msg.toString(), surface) }
    }

    // Android's SurfaceHolder contract requires us to stop using the native
    // handle *before* surfaceDestroyed returns. No redraw can pass this fence.
    fun barrier(msg: JSONObject) {
        if (closed) return
        val done = CountDownLatch(1)
        if (
            gpu.post {
                try {
                    dispatch(msg.toString())
                } finally {
                    done.countDown()
                }
            }
        )
            done.await()
    }

    fun run(enable: Boolean) {
        if (active == enable || closed) return
        active = enable
        if (active) clock.postFrameCallback(this) else clock.removeFrameCallback(this)
    }

    override fun doFrame(frameTimeNanos: Long) {
        if (!active || closed) return
        if (queued.compareAndSet(false, true)) {
            gpu.post {
                try {
                    dispatch("""{"type":"frame"}""")
                } finally {
                    queued.set(false)
                }
            }
        }
        clock.postFrameCallback(this)
    }

    override fun close() {
        run(false)
        barrier(event("shutdown"))
        closed = true
        thread.quitSafely()
    }
}

internal class LyricsSurface(
    context: Context,
    private val engine: Engine,
    private val overlay: Boolean,
) : SurfaceView(context), SurfaceHolder.Callback {
    init {
        if (overlay) {
            setZOrderOnTop(true)
            holder.setFormat(PixelFormat.TRANSLUCENT)
        }
        holder.addCallback(this)
        if (!overlay) {
            setOnTouchListener { v, e ->
                if (e.actionMasked == MotionEvent.ACTION_UP) v.performClick()
                if (e.pointerCount == 1 && e.actionMasked <= MotionEvent.ACTION_CANCEL) {
                    engine.submit(
                        event("touch", "x" to e.x, "y" to e.y, "action" to e.actionMasked)
                    )
                } else if (e.pointerCount > 1) {
                    engine.submit(event("touch", "action" to MotionEvent.ACTION_CANCEL))
                }
                true
            }
        }
    }

    override fun surfaceCreated(holder: SurfaceHolder) = Unit

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
        engine.submit(
            event(
                "attach",
                "overlay" to overlay,
                "w" to width,
                "h" to height,
                "density" to resources.displayMetrics.density,
                "tablet" to (resources.configuration.smallestScreenWidthDp >= 600),
            ),
            holder.surface,
        )
    }

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        engine.barrier(event("detach", "overlay" to overlay))
    }
}
