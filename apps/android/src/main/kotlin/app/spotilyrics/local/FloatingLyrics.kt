package app.spotilyrics.local

import android.app.Dialog
import android.content.Context
import android.graphics.Color
import android.graphics.PixelFormat
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.provider.Settings
import android.view.Gravity
import android.view.MotionEvent
import android.view.Window
import android.view.WindowManager
import android.view.WindowManager.LayoutParams
import java.util.function.Consumer
import kotlin.math.roundToInt

internal class FloatingLyrics(
    private val context: Context,
    private val engine: Engine,
    private val update: () -> Unit,
) : AutoCloseable {
    private val wm = context.getSystemService(WindowManager::class.java)
    private val preferences = context.getSharedPreferences("floating", Context.MODE_PRIVATE)
    private val dpi
        get() = context.resources.displayMetrics.density

    private val params =
        LayoutParams(
                0,
                0,
                LayoutParams.TYPE_APPLICATION_OVERLAY,
                LayoutParams.FLAG_NOT_FOCUSABLE or LayoutParams.FLAG_NOT_TOUCH_MODAL,
                PixelFormat.TRANSLUCENT,
            )
            .apply {
                gravity = Gravity.TOP or Gravity.CENTER_HORIZONTAL
                x = preferences.getInt("x", 0)
                y = preferences.getInt("y", (120 * dpi).roundToInt())
                title = "SpotiLyrics 桌面歌词"
            }
    private var dialog: Dialog? = null
    val visible
        get() = dialog?.isShowing == true

    private var height = 94
    private var radius = 0
    private val blurListener =
        Consumer<Boolean> { enabled -> engine.submit(event("backdrop", "enabled" to enabled)) }

    fun observeBlur() {
        if (Build.VERSION.SDK_INT >= 31) {
            wm.addCrossWindowBlurEnabledListener(context.mainExecutor, blurListener)
        } else {
            blurListener.accept(false)
        }
    }

    fun stopObservingBlur() {
        if (Build.VERSION.SDK_INT >= 31) {
            wm.removeCrossWindowBlurEnabledListener(blurListener)
        }
    }

    fun blur(dp: Int) {
        radius = dp.coerceIn(0, 40)
        if (Build.VERSION.SDK_INT >= 31) {
            dialog?.window?.setBackgroundBlurRadius((radius * dpi).roundToInt())
        }
    }

    private fun refresh() {
        val dm = context.resources.displayMetrics
        params.width = (dm.widthPixels * 0.8f).roundToInt()
        params.height = (height * dpi).roundToInt()
        val border = (dm.widthPixels - params.width) / 2
        params.x = params.x.coerceIn(-border, border)
        params.y = params.y.coerceIn(0, (dm.heightPixels - params.height).coerceAtLeast(0))
        dialog?.window?.attributes = params
    }

    fun relayout() {
        if (visible) {
            refresh()
            blur(radius)
        }
    }

    fun size(dp: Int) {
        height = dp.coerceIn(36, 190)
        refresh()
    }

    fun clickThrough(value: Boolean) {
        params.flags =
            if (value) params.flags or LayoutParams.FLAG_NOT_TOUCHABLE
            else params.flags and LayoutParams.FLAG_NOT_TOUCHABLE.inv()
        // Stay within Android's untrusted touch opacity rule for overlays.
        params.alpha = if (value) 0.75f else 1f
        refresh()
    }

    fun show(through: Boolean) {
        if (visible || !Settings.canDrawOverlays(context)) return
        clickThrough(through)
        val surface = LyricsSurface(context, engine, true)
        var x = 0f
        var y = 0f
        var last = 0L
        surface.setOnTouchListener { v, e ->
            when (e.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    x = e.rawX - params.x
                    y = e.rawY - params.y
                }
                MotionEvent.ACTION_MOVE -> {
                    params.x = (e.rawX - x).roundToInt()
                    params.y = (e.rawY - y).roundToInt()
                    refresh()
                }
                MotionEvent.ACTION_UP -> {
                    v.performClick()
                    preferences.edit().putInt("x", params.x).putInt("y", params.y).apply()
                    if (e.eventTime - e.downTime < 250 && e.eventTime - last < 310) close()
                    last = e.eventTime
                }
            }
            true
        }
        // A real Window is required for region-limited compositor blur.
        // FLAG_BLUR_BEHIND would blur the entire app below the lyrics.
        val container = Dialog(context, android.R.style.Theme_Translucent_NoTitleBar)
        container.requestWindowFeature(Window.FEATURE_NO_TITLE)
        container.setCancelable(false)
        val win = requireNotNull(container.window)
        win.setType(LayoutParams.TYPE_APPLICATION_OVERLAY)
        win.setBackgroundDrawable(
            GradientDrawable().apply {
                setColor(Color.TRANSPARENT)
                cornerRadius = 18f * dpi
            }
        )
        container.setContentView(surface)
        win.attributes = params
        container.show()
        dialog = container
        blur(radius)
        engine.submit(event("overlay", "open" to true))
        update()
    }

    override fun close() {
        val container = dialog ?: return
        dialog = null
        radius = 0
        container.dismiss()
        engine.submit(event("overlay", "open" to false))
        update()
    }
}
