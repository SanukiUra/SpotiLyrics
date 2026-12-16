@file:Suppress("DEPRECATION", "OVERRIDE_DEPRECATION")

package app.spotilyrics.local

import android.Manifest
import android.app.Activity
import android.app.AlertDialog
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.media.projection.MediaProjectionManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
import android.provider.Settings
import android.util.Log
import android.view.View
import android.view.WindowInsets
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.Toast
import java.io.File
import kotlin.concurrent.thread
import org.json.JSONObject

class MainActivity : Activity() {
    private lateinit var engine: Engine
    private lateinit var media: LocalMedia
    private lateinit var overlay: FloatingLyrics
    private lateinit var display: LyricsSurface
    private var fileEpoch = 0L
    private var visible = false
    private var waitingOverlay = false
    private var warned: String? = null
    private val capture by lazy { getSystemService(MediaProjectionManager::class.java) }
    private val captureRequest = 302
    private val accessRequest = 303
    private val fileRequest = 304

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        engine = Engine(::handle)
        media = LocalMedia(this, ::message)
        overlay = FloatingLyrics(this, engine, ::refresh)
        engine.submit(
            event(
                "init",
                "files" to filesDir.absolutePath,
                "cache" to cacheDir.absolutePath,
                "locales" to resources.configuration.locales.toLanguageTags(),
                "tablet" to (resources.configuration.smallestScreenWidthDp >= 600),
                "offline" to intent.getBooleanExtra("offline", false),
                "demo" to intent.getBooleanExtra("demo", false),
                "paused" to intent.getBooleanExtra("paused", false),
                "position" to intent.getIntExtra("position", 0).coerceAtLeast(0),
            )
        )
        overlay.observeBlur()
        display = LyricsSurface(this, engine, false)
        setContentView(display)
        if (Build.VERSION.SDK_INT >= 30) {
            display.setOnApplyWindowInsetsListener { v, insets ->
                val safe =
                    insets.getInsets(
                        WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout()
                    )
                val p = v.layoutParams as android.widget.FrameLayout.LayoutParams
                // Native layout uses the full logical screen for the tablet
                // breakpoint. Apply the vertical insets to controls in Rust.
                if (safe.left != p.leftMargin || safe.right != p.rightMargin) {
                    p.setMargins(safe.left, 0, safe.right, 0)
                    v.layoutParams = p
                }
                val dpi = resources.displayMetrics.density
                engine.submit(
                    event("insets", "top" to safe.top / dpi, "bottom" to safe.bottom / dpi)
                )
                insets
            }
            window.setDecorFitsSystemWindows(false)
        }
        OutputCapture.changed = { enabled ->
            engine.submit(event("capturing", "enabled" to enabled))
        }
        engine.submit(event("capturing", "enabled" to OutputCapture.active))
        if (Build.VERSION.SDK_INT >= 33)
            onBackInvokedDispatcher.registerOnBackInvokedCallback(
                android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT
            ) {
                back()
            }
    }

    private fun back() {
        engine.submit(event("back"))
    }

    override fun onBackPressed() = back()

    private fun message(text: String) {
        engine.submit(event("message", "text" to text))
    }

    private fun refresh() {
        media.watch(visible || overlay.visible)
        engine.run(visible || overlay.visible)
    }

    override fun onStart() {
        super.onStart()
        visible = true
        engine.submit(event("active", "value" to true))
        refresh()
    }

    override fun onResume() {
        super.onResume()
        val granted = Settings.canDrawOverlays(this)
        if (!granted && overlay.visible) overlay.close()
        engine.submit(
            event(
                "permissions",
                "media" to media.authorized(),
                "overlay" to granted,
                "request" to waitingOverlay,
            )
        )
        if (waitingOverlay && !granted) message("尚未获得悬浮窗权限")
        waitingOverlay = false
    }

    override fun onStop() {
        visible = false
        engine.submit(event("active", "value" to false))
        refresh()
        super.onStop()
    }

    override fun onDestroy() {
        overlay.stopObservingBlur()
        overlay.close()
        OutputCapture.changed = null
        stopService(Intent(this, OutputCapture::class.java))
        media.close()
        engine.close()
        super.onDestroy()
    }

    override fun onConfigurationChanged(config: Configuration) {
        super.onConfigurationChanged(config)
        display.requestApplyInsets()
        overlay.relayout()
    }

    private fun chooseFile(epoch: Long) {
        fileEpoch = epoch
        startActivityForResult(
            Intent(Intent.ACTION_OPEN_DOCUMENT)
                .addCategory(Intent.CATEGORY_OPENABLE)
                .setType("*/*")
                .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true),
            fileRequest,
        )
    }

    private fun name(uri: Uri): String {
        val title =
            contentResolver
                .query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
                ?.use { if (it.moveToFirst()) it.getString(0) else null }
        return title?.substringAfterLast('/')?.take(120) ?: "导入歌词.lrc"
    }

    private fun importFiles(intent: Intent) {
        val epoch = fileEpoch
        val clip = intent.clipData
        val selection =
            if (clip == null) listOfNotNull(intent.data)
            else (0 until minOf(clip.itemCount, 2)).mapNotNull { clip.getItemAt(it).uri }
        thread(name = "Lyrics import") {
            runCatching {
                    // Only read user-selected streams. Never follow file:// URIs
                    // supplied by a third-party picker into app-private storage.
                    val items =
                        selection
                            .filter { it.scheme == "content" }
                            .map { it to name(it) }
                            .sortedBy { it.second.endsWith(".trans.lrc", true) }
                    val folder = File(cacheDir, "imports")
                    folder.mkdirs()
                    folder
                        .listFiles()
                        ?.filter { System.currentTimeMillis() - it.lastModified() > 86400000 }
                        ?.forEach { it.deleteRecursively() }
                    val unique = File(folder, System.nanoTime().toString()).apply { mkdir() }
                    val path = File(unique, items.first().second)
                    for ((i, pair) in items.withIndex()) {
                        val file =
                            if (i == 0) path
                            else File(unique, path.nameWithoutExtension + ".trans.lrc")
                        contentResolver.openInputStream(pair.first)!!.use { stream ->
                            file.outputStream().use { output ->
                                val b = ByteArray(8192)
                                var count = 0
                                while (true) {
                                    val n = stream.read(b)
                                    if (n < 0) break
                                    count += n
                                    require(count <= 2097152)
                                    output.write(b, 0, n)
                                }
                            }
                        }
                    }
                    engine.submit(event("import", "epoch" to epoch, "path" to path.absolutePath))
                }
                .onFailure { message("导入失败，请选择 2 MiB 以内的同步歌词") }
        }
    }

    private fun edit(r: JSONObject) {
        val song =
            EditText(this).apply {
                setText(r.getString("title"))
                hint = "歌名"
                setSingleLine()
            }
        val artist =
            EditText(this).apply {
                setText(r.getString("artist"))
                hint = "歌手"
                setSingleLine()
            }
        val panel =
            LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                val p = (16 * resources.displayMetrics.density).toInt()
                setPadding(p, p, p, p)
                addView(song)
                addView(artist)
            }
        val dialog =
            AlertDialog.Builder(this)
                .setTitle("手动匹配歌词")
                .setView(panel)
                .setPositiveButton("搜索") { _, _ ->
                    engine.submit(
                        event(
                            "edit",
                            "title" to song.text.toString().take(250),
                            "artist" to artist.text.toString().take(250),
                        )
                    )
                }
                .setNegativeButton("取消", null)
                .show()
        (if (r.getInt("index") == 0) song else artist).apply {
            requestFocus()
            selectAll()
        }
        dialog.window?.setSoftInputMode(
            android.view.WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE
        )
    }

    private fun authorizeAudio() {
        if (
            checkSelfPermission(Manifest.permission.RECORD_AUDIO) !=
                PackageManager.PERMISSION_GRANTED
        )
            requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), accessRequest)
        else startActivityForResult(capture.createScreenCaptureIntent(), captureRequest)
    }

    override fun onRequestPermissionsResult(
        requestCode: Int,
        permissions: Array<out String>,
        results: IntArray,
    ) {
        super.onRequestPermissionsResult(requestCode, permissions, results)
        if (requestCode == accessRequest) {
            if (results.firstOrNull() == PackageManager.PERMISSION_GRANTED) authorizeAudio()
            else engine.submit(event("capturing", "enabled" to false))
        }
    }

    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == captureRequest) {
            if (resultCode == RESULT_OK && data != null)
                startForegroundService(
                    Intent(this, OutputCapture::class.java).putExtra("capture", data)
                )
            else engine.submit(event("capturing", "enabled" to false))
        }
        if (requestCode == fileRequest && resultCode == RESULT_OK && data != null) importFiles(data)
    }

    private fun fullscreen(enable: Boolean) {
        if (Build.VERSION.SDK_INT >= 30) {
            if (enable) window.insetsController?.hide(WindowInsets.Type.systemBars())
            else window.insetsController?.show(WindowInsets.Type.systemBars())
        } else {
            window.decorView.systemUiVisibility =
                if (enable)
                    View.SYSTEM_UI_FLAG_FULLSCREEN or
                        View.SYSTEM_UI_FLAG_HIDE_NAVIGATION or
                        View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                else View.SYSTEM_UI_FLAG_VISIBLE
        }
    }

    private fun handle(r: JSONObject) {
        runCatching {
                when (r.getString("op")) {
                    "mediaPermission" ->
                        AlertDialog.Builder(this)
                            .setTitle("访问本机播放器")
                            .setMessage("Android 需要通知使用权才能列出媒体会话。应用只读取本机播放器状态并发送播放控制，不读取消息内容。")
                            .setPositiveButton("打开系统设置") { _, _ ->
                                startActivity(
                                    Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS)
                                )
                            }
                            .setNegativeButton("取消", null)
                            .show()
                    "overlayPermission" -> {
                        waitingOverlay = true
                        startActivity(
                            Intent(
                                Settings.ACTION_MANAGE_OVERLAY_PERMISSION,
                                Uri.parse("package:$packageName"),
                            )
                        )
                    }
                    "overlay" ->
                        if (r.getBoolean("open")) overlay.show(r.optBoolean("through"))
                        else overlay.close()
                    "through" -> overlay.clickThrough(r.getBoolean("enabled"))
                    "overlaySize" -> overlay.size(r.getInt("height"))
                    "overlayBlur" -> overlay.blur(r.getInt("radius"))
                    "file" -> chooseFile(r.getLong("epoch"))
                    "edit" -> edit(r)
                    "capture" ->
                        if (r.getBoolean("enabled")) authorizeAudio()
                        else stopService(Intent(this, OutputCapture::class.java))
                    "fullscreen" -> fullscreen(r.getBoolean("enabled"))
                    "leave" -> if (overlay.visible) moveTaskToBack(true) else finish()
                    "error" ->
                        if (warned != r.getString("text")) {
                            warned = r.getString("text")
                            Log.e("SpotiLyrics", warned.orEmpty())
                            Toast.makeText(this, warned, Toast.LENGTH_LONG).show()
                        }
                    "play",
                    "pause",
                    "next",
                    "previous",
                    "seek" -> media.send(r)
                }
            }
            .onFailure { message("当前设备不支持此操作") }
    }
}
