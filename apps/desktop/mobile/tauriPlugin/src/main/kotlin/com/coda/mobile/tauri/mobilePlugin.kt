package com.coda.mobile.tauri

import android.Manifest
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.graphics.Insets
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.DocumentsContract
import android.util.Log
import android.view.HapticFeedbackConstants
import android.view.View
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import android.webkit.JavascriptInterface
import android.webkit.MimeTypeMap
import android.webkit.WebView
import androidx.activity.result.ActivityResult
import androidx.appcompat.app.AppCompatActivity
import androidx.core.app.ActivityCompat
import androidx.lifecycle.Lifecycle
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import app.tauri.plugin.PluginManager
import java.io.IOException
import java.util.Locale
import java.util.concurrent.atomic.AtomicBoolean
import org.json.JSONObject

@InvokeArg
internal class hapticArgs {
  var kind: String? = null
}

@InvokeArg
internal class systemBarsArgs {
  var dark: Boolean = false
}

@InvokeArg
internal class saveExportArgs {
  var requestId: String? = null
  var url: String? = null
  var fileName: String? = null
}

private data class pendingExport(
  val requestId: String,
  val url: String,
  val token: String,
  val invoke: Invoke,
)

@TauriPlugin
class mobilePlugin(initialActivity: Activity) : Plugin(initialActivity) {
  companion object {
    private val uuidRegex = Regex("^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$")
    private val exportPathRegex = Regex("^/api/mobile/exports/[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$")
    private val invalidNameRegex = Regex("[\\\\/\\x00-\\x1f\\x7f]")
    private var notificationPermissionRequested = false

    @Volatile private var registeredInstance: mobilePlugin? = null
    @Volatile private var activePlugin: mobilePlugin? = null
    @Volatile private var hostStateObserverOwner: Activity? = null
    @Volatile private var hostStateObserver: ((phase: String, origin: Uri?) -> Unit)? = null
    @Volatile private var fileChooserActive = false

    fun setHostStateObserver(owner: Activity, observer: (phase: String, origin: Uri?) -> Unit) {
      hostStateObserverOwner = owner
      hostStateObserver = observer
    }

    fun clearHostStateObserver(owner: Activity) {
      if (hostStateObserverOwner === owner) {
        hostStateObserverOwner = null
        hostStateObserver = null
      }
    }

    fun onActivityWebViewCreated(activity: Activity, webView: WebView) {
      registeredInstance?.bindToWebView(activity, webView)
    }

    fun setFileChooserActive(active: Boolean) {
      fileChooserActive = active
    }

    fun hasPendingSave(): Boolean {
      return activePlugin?.pendingSave != null
    }

    fun currentLocalOrigin(): Uri? {
      val origin = activePlugin?.localOrigin
      if (origin != null) return origin
      val raw = mobileService.snapshot().origin ?: return null
      return runCatching { Uri.parse(raw) }.getOrNull()
    }

    fun isLocalOrigin(uri: Uri?): Boolean {
      val origin = currentLocalOrigin()
      return origin != null &&
        uri != null &&
        uri.scheme == "http" &&
        uri.host == "127.0.0.1" &&
        uri.userInfo == null &&
        uri.port == origin.port
    }

    fun performHaptic(kind: String) {
      activePlugin?.performHapticInternal(kind)
    }

    private fun isActivityResumed(activity: Activity): Boolean {
      if (activity.isFinishing || activity.isDestroyed) return false
      val state = (activity as? AppCompatActivity)?.lifecycle?.currentState
      return state?.isAtLeast(Lifecycle.State.RESUMED) ?: activity.hasWindowFocus()
    }

    @Suppress("DEPRECATION")
    fun onWindowFocusGained(activity: Activity) {
      if (isActivityResumed(activity)) {
        mobileService.resumeActivity(activity)
      } else if (!activity.isFinishing && !activity.isDestroyed) {
        mobileService.ensureService(activity)
      }
      val dark = activePlugin?.darkSystemBars ?: false
      if (Build.VERSION.SDK_INT >= 30) {
        activity.window?.setDecorFitsSystemWindows(false)
        val controller = activity.window?.decorView?.windowInsetsController ?: return
        controller.show(WindowInsets.Type.systemBars())
        val light = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
        controller.setSystemBarsAppearance(if (dark) 0 else light, light)
      } else {
        activity.window?.decorView?.systemUiVisibility = View.SYSTEM_UI_FLAG_LAYOUT_STABLE
      }
    }
  }

  private val mainHandler = Handler(Looper.getMainLooper())

  @Volatile private var currentActivity: Activity = initialActivity
  @Volatile private var localOrigin: Uri? = null
  private var webView: WebView? = null
  private var pendingSave: pendingExport? = null
  private var darkSystemBars = false
  private var lastHapticAt = 0L
  private val speech = mobileSpeech({ currentActivity }, mainHandler, { webView }, { isLocalPage() })

  init {
    registeredInstance = this
  }

  private val hostListener = object : mobileService.listener {
    override fun onHostReady(origin: Uri) {
      localOrigin = origin
      hostStateObserver?.invoke("ready", origin)
      // 只向事件通道发出端口与阶段，不将一次性启动 token 暴露给任意事件监听器。
      val payload = JSObject().put("phase", "ready").put("port", origin.port)
      trigger("hostState", payload)
    }

    override fun onHostError(message: String, error: Exception?) {
      localOrigin = null
      hostStateObserver?.invoke("error", null)
      val payload = JSObject().put("phase", "error").put("error", message)
      trigger("hostState", payload)
    }

    override fun onActivityCountChanged(count: Int) {
      val host = currentActivity
      if (count <= 0 || Build.VERSION.SDK_INT < 33 || notificationPermissionRequested || host.isDestroyed || host.isFinishing) return
      notificationPermissionRequested = true
      if (host.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED) return
      try {
        ActivityCompat.requestPermissions(host, arrayOf(Manifest.permission.POST_NOTIFICATIONS), 4)
      } catch (error: RuntimeException) {
        Log.w("CODAMobile", "Unable to request notification permission", error)
      }
    }
  }

  override fun load(webView: WebView) {
    bindToWebView(PluginManager.activity ?: currentActivity, webView)
  }

  // Tauri PluginManager 在同进程重建 Activity/WebView 时因 plugin.loaded 已为 true 不会再调 load()；
  // 由 load() 与 MainActivity.onWebViewCreate 共用幂等绑定入口，刷新当前 Activity 与 WebView 引用。
  internal fun bindToWebView(hostActivity: Activity, targetWebView: WebView) {
    if (currentActivity === hostActivity && this.webView === targetWebView && activePlugin === this) {
      return
    }
    if (this.webView != null && this.webView !== targetWebView) {
      speech.release()
    }
    mobileVault.initRuntime(hostActivity.applicationContext)
    currentActivity = hostActivity
    activePlugin = this
    this.webView = targetWebView
    mainHandler.post {
      if (currentActivity !== hostActivity || this.webView !== targetWebView || hostActivity.isDestroyed) return@post
      applyEdgeToEdge()
      applySystemBars(darkSystemBars)
      // 保留页面既有 window.codaNative.haptic(kind) 白名单入口，仅触发系统触感并限频，不返回任何信息。
      // 长按语音（docs/mobileCodaDesign.md M-D6）：speech* 只在本机宿主页面生效，结果经 codaSpeech 页面事件回传。
      targetWebView.addJavascriptInterface(object {
        @JavascriptInterface
        fun haptic(kind: String) {
          mainHandler.post { performHapticInternal(kind) }
        }

        @JavascriptInterface
        fun speechAvailable(): Boolean = speech.available()

        @JavascriptInterface
        fun speechStart(lang: String?): String = speech.start(lang)

        @JavascriptInterface
        fun speechStop() = speech.stop()

        @JavascriptInterface
        fun speechCancel() = speech.cancel()
      }, "codaNative")
    }
    mobileService.attachActivity(hostActivity, hostListener)
    // 冷启动时 MainActivity.onResume 早于 Tauri PluginManager.load 执行，绑定时按生命周期同步当前前台状态。
    if (isActivityResumed(hostActivity)) {
      mobileService.resumeActivity(hostActivity)
    } else {
      mobileService.ensureService(hostActivity)
    }
  }

  override fun onResume(activity: AppCompatActivity) {
    currentActivity = activity
    activePlugin = this
    mobileService.resumeActivity(activity)
    mainHandler.post { applySystemBars(darkSystemBars) }
  }

  override fun onPause(activity: AppCompatActivity) {
    if (currentActivity !== activity) return
    speech.cancel()
    mobileService.pauseActivity()
  }

  override fun onDestroy(activity: AppCompatActivity) {
    if (currentActivity !== activity) return
    speech.release()
    if (activePlugin === this) activePlugin = null
    val activeSave = pendingSave
    pendingSave = null
    if (activeSave != null) {
      finishSave(activeSave, null, "应用已关闭", resolveInvoke = false)
      activeSave.invoke.reject("应用已关闭")
    }
    mobileService.detachActivity(hostListener, activity.isFinishing && !activity.isChangingConfigurations)
    mainHandler.removeCallbacksAndMessages(null)
    webView = null
  }

  @Command
  fun snapshot(invoke: Invoke) {
    val state = mobileService.snapshot()
    val result = JSObject()
      .put("phase", state.phase)
      .put("activeCount", state.activeCount)
    if (state.origin != null) result.put("origin", state.origin)
    if (state.error != null) result.put("error", state.error)
    invoke.resolve(result)
  }

  @Command
  fun ensureService(invoke: Invoke) {
    mainHandler.post {
      mobileService.ensureService(currentActivity)
      applySystemBars(darkSystemBars)
      invoke.resolve()
    }
  }

  @Command
  fun haptic(invoke: Invoke) {
    val args = invoke.parseArgs(hapticArgs::class.java)
    val kind = args.kind
    if (kind != "tap" && kind != "back" && kind != "long") {
      invoke.reject("不支持的触感类型")
      return
    }
    mainHandler.post {
      performHapticInternal(kind)
      invoke.resolve()
    }
  }

  @Command
  fun systemBars(invoke: Invoke) {
    val args = invoke.parseArgs(systemBarsArgs::class.java)
    mainHandler.post {
      applySystemBars(args.dark)
      invoke.resolve()
    }
  }

  @Command
  fun restart(invoke: Invoke) {
    mainHandler.post {
      val host = currentActivity
      if (host.isFinishing || host.isDestroyed) {
        invoke.reject("应用正在退出")
        return@post
      }
      if (!isLocalPage() && !isBuiltInErrorPage() && !mobileService.isInErrorState()) {
        invoke.reject("仅允许在本机页面或错误状态下重启")
        return@post
      }
      localOrigin = null
      hostStateObserver?.invoke("restarting", null)
      trigger("hostState", JSObject().put("phase", "restarting"))
      val settled = AtomicBoolean(false)
      mobileService.restartHost(
        host,
        onRestarted = {
          if (settled.compareAndSet(false, true)) invoke.resolve()
        },
        onError = { message, _ ->
          if (settled.compareAndSet(false, true)) invoke.reject(message)
        },
      )
    }
  }

  @Command
  fun exit(invoke: Invoke) {
    mainHandler.post {
      if (!isLocalPage() && !isBuiltInLoadingPage() && !mobileService.isInErrorState()) {
        invoke.reject("当前页面无权关闭应用")
        return@post
      }
      currentActivity.finish()
      invoke.resolve()
    }
  }

  @Command
  fun saveExport(invoke: Invoke) {
    val args = invoke.parseArgs(saveExportArgs::class.java)
    mainHandler.post {
      val requestId = args.requestId
      val rawUrl = args.url
      val fileName = args.fileName
      val origin = localOrigin
      val token = origin?.getQueryParameter("token")
      if (!isLocalPage() || origin == null || token.isNullOrEmpty() || requestId == null || !uuidRegex.matches(requestId)) {
        invoke.reject("无效的导出上下文")
        return@post
      }
      val source = rawUrl?.let(Uri::parse)
      val encodedPath = source?.encodedPath
      val trimmedName = fileName?.trim()
      if (
        rawUrl == null ||
        rawUrl.contains('\\') ||
        rawUrl.contains('%') ||
        !isLocalOrigin(source) ||
        source?.query != null ||
        source?.fragment != null ||
        encodedPath == null ||
        !exportPathRegex.matches(encodedPath) ||
        fileName == null ||
        trimmedName.isNullOrEmpty() ||
        trimmedName == "." ||
        trimmedName == ".." ||
        fileName.length > 255 ||
        invalidNameRegex.containsMatchIn(fileName)
      ) {
        notifySave(requestId, false, "无效的导出请求")
        invoke.reject("无效的导出请求")
        return@post
      }
      if (pendingSave != null || fileChooserActive) {
        val cleanupOnly = pendingExport(requestId, rawUrl, token, invoke)
        finishSave(cleanupOnly, null, "请先完成当前文件选择", resolveInvoke = true)
        return@post
      }
      val intent = Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE)
      intent.putExtra(
        DocumentsContract.EXTRA_INITIAL_URI,
        DocumentsContract.buildDocumentUri("com.android.externalstorage.documents", "primary:Download"),
      )
      val extension = if (fileName.contains(".")) fileName.substringAfterLast('.').lowercase(Locale.ROOT) else ""
      val mimeType = MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension) ?: "application/octet-stream"
      intent.setType(mimeType).putExtra(Intent.EXTRA_TITLE, fileName)
      val current = pendingExport(requestId, rawUrl, token, invoke)
      pendingSave = current
      try {
        startActivityForResult(invoke, intent, "onSaveExportResult")
      } catch (_: ActivityNotFoundException) {
        pendingSave = null
        finishSave(current, null, "未找到系统文件保存器", resolveInvoke = true)
      }
    }
  }

  @ActivityCallback
  private fun onSaveExportResult(invoke: Invoke, result: ActivityResult) {
    mainHandler.post {
      val current = pendingSave ?: return@post
      pendingSave = null
      val destination = if (result.resultCode == Activity.RESULT_OK) result.data?.data else null
      finishSave(current, destination, null, resolveInvoke = true)
    }
  }

  private fun finishSave(
    export: pendingExport,
    destination: Uri?,
    failure: String?,
    resolveInvoke: Boolean,
  ) {
    val cookie = "codaMobile=${export.token}"
    val resolver = currentActivity.applicationContext.contentResolver
    Thread({
      var saved = false
      var errorMessage = failure
      try {
        if (destination != null) {
          if (destination.scheme != "content") throw IOException("系统返回了无效的保存位置")
          val connection = mobilePayload.openExport(export.url, cookie, "GET")
          try {
            if (connection.responseCode != 200) throw IOException("读取导出文件失败（HTTP ${connection.responseCode}）")
            connection.inputStream.use { input ->
              val output = resolver.openOutputStream(destination, "w") ?: throw IOException("无法打开保存位置")
              output.use { outputStream -> mobilePayload.copyStream(input, outputStream) }
            }
            saved = true
          } finally {
            connection.disconnect()
          }
        }
      } catch (error: Exception) {
        Log.e("CODAMobile", "导出文件失败", error)
        errorMessage = "导出文件失败：${error.message}"
      } finally {
        try {
          val cleanup = mobilePayload.openExport(export.url, cookie, "DELETE")
          try {
            val code = cleanup.responseCode
            if (code >= 400 && code != 404) Log.w("CODAMobile", "清理导出文件失败：HTTP $code")
          } finally {
            cleanup.disconnect()
          }
        } catch (error: IOException) {
          Log.w("CODAMobile", "清理导出文件失败", error)
        }
      }
      notifySave(export.requestId, saved, errorMessage)
      if (resolveInvoke) {
        val result = JSObject().put("saved", saved)
        if (errorMessage != null) result.put("error", errorMessage)
        mainHandler.post { export.invoke.resolve(result) }
      }
    }, "mobileExport").start()
  }

  private fun notifySave(requestId: String, saved: Boolean, error: String?) {
    val detail = HashMap<String, Any>()
    detail["requestId"] = requestId
    detail["saved"] = saved
    if (error != null) detail["error"] = error
    val encoded = JSONObject(detail as Map<*, *>).toString()
      .replace("\u2028", "\\u2028")
      .replace("\u2029", "\\u2029")
    mainHandler.post {
      if (!isLocalPage()) return@post
      webView?.evaluateJavascript(
        "window.dispatchEvent(new CustomEvent('coda:mobile-save',{detail:$encoded}))",
        null,
      )
    }
  }

  @Suppress("DEPRECATION")
  private fun applyEdgeToEdge() {
    val window = currentActivity.window ?: return
    if (Build.VERSION.SDK_INT >= 30) {
      window.setDecorFitsSystemWindows(false)
      window.statusBarColor = Color.TRANSPARENT
      window.navigationBarColor = Color.TRANSPARENT
      window.isStatusBarContrastEnforced = false
      window.isNavigationBarContrastEnforced = false
      val attributes = window.attributes
      attributes.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
      window.attributes = attributes
      val content = window.decorView.findViewById<View>(android.R.id.content) ?: return
      content.setOnApplyWindowInsetsListener { view, insets ->
        val ime = insets.getInsets(WindowInsets.Type.ime()).bottom
        view.setPadding(0, 0, 0, ime)
        val builder = WindowInsets.Builder(insets).setInsets(WindowInsets.Type.ime(), Insets.NONE)
        if (ime > 0) {
          val bars = insets.getInsets(WindowInsets.Type.systemBars())
          val cutout = insets.getInsets(WindowInsets.Type.displayCutout())
          builder.setInsets(WindowInsets.Type.systemBars(), Insets.of(bars.left, bars.top, bars.right, 0))
          builder.setInsets(WindowInsets.Type.displayCutout(), Insets.of(cutout.left, cutout.top, cutout.right, 0))
        }
        builder.build()
      }
    } else if (Build.VERSION.SDK_INT >= 28) {
      // ACT: Android 8–10 仍由系统留出系统栏，不做沉浸；需要时再按 systemUiVisibility 适配。
      val attributes = window.attributes
      attributes.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_NEVER
      window.attributes = attributes
    }
  }

  private fun applySystemBars(dark: Boolean) {
    darkSystemBars = dark
    if (Build.VERSION.SDK_INT < 30) return
    val light = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
    currentActivity.window?.decorView?.windowInsetsController?.setSystemBarsAppearance(if (dark) 0 else light, light)
  }

  private fun performHapticInternal(kind: String) {
    val view = webView ?: return
    val constant = when (kind) {
      "tap" -> HapticFeedbackConstants.KEYBOARD_TAP
      "back" -> HapticFeedbackConstants.VIRTUAL_KEY
      "long" -> HapticFeedbackConstants.LONG_PRESS
      else -> return
    }
    val now = SystemClock.uptimeMillis()
    if (now - lastHapticAt < 40) return
    lastHapticAt = now
    view.performHapticFeedback(constant)
  }

  private fun isLocalOrigin(uri: Uri?): Boolean {
    val origin = localOrigin
    return origin != null &&
      uri != null &&
      uri.scheme == "http" &&
      uri.host == "127.0.0.1" &&
      uri.userInfo == null &&
      uri.port == origin.port
  }

  private fun isLocalPage(): Boolean {
    if (currentActivity.isDestroyed) return false
    val url = webView?.url ?: return false
    return isLocalOrigin(Uri.parse(url))
  }

  private fun isBuiltInLoadingPage(): Boolean {
    if (currentActivity.isDestroyed) return false
    val raw = webView?.url ?: return false
    val uri = Uri.parse(raw)
    return uri.host == "tauri.localhost" && (uri.scheme == "http" || uri.scheme == "https" || uri.scheme == "tauri")
  }

  private fun isBuiltInErrorPage(): Boolean {
    if (!isBuiltInLoadingPage()) return false
    val raw = webView?.url ?: return false
    return !Uri.parse(raw).getQueryParameter("error").isNullOrEmpty()
  }
}
