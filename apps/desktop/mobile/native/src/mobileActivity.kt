package com.coda.mobile

import android.Manifest
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.Insets
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.text.method.ScrollingMovementMethod
import android.util.Log
import android.view.Gravity
import android.view.KeyEvent
import android.view.View
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import android.window.OnBackInvokedCallback
import android.window.OnBackInvokedDispatcher
import android.webkit.CookieManager
import android.webkit.MimeTypeMap
import android.webkit.PermissionRequest
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.FrameLayout
import android.widget.ProgressBar
import android.widget.TextView
import android.widget.Toast
import java.io.BufferedReader
import java.io.ByteArrayInputStream
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStreamReader
import java.nio.charset.StandardCharsets
import java.util.Locale
import java.util.UUID
import java.util.concurrent.TimeUnit
import org.json.JSONObject
import org.json.JSONTokener
import org.mozilla.geckoview.AllowOrDeny
import org.mozilla.geckoview.GeckoResult
import org.mozilla.geckoview.GeckoRuntime
import org.mozilla.geckoview.GeckoRuntimeSettings
import org.mozilla.geckoview.GeckoSession
import org.mozilla.geckoview.GeckoView
import org.mozilla.geckoview.WebExtension
import org.mozilla.geckoview.WebRequestError

class mobileActivity : Activity() {
  companion object {
    private val uuidRegex = Regex("^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$")
    private val exportPathRegex = Regex("^/api/mobile/exports/[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$")
    private val invalidNameRegex = Regex("[\\\\/\\x00-\\x1f]")
    private val sourceLineRegex = Regex("^\\s*\\d+\\s*\\|.*")
    private var geckoRuntime: GeckoRuntime? = null
  }

  private val mainHandler = Handler(Looper.getMainLooper())
  private val processLock = Any()

  @Volatile private var stopping = false
  @Volatile private var localOrigin: Uri? = null
  private var bunProcess: Process? = null
  private lateinit var root: FrameLayout
  private var webView: WebView? = null
  private var geckoView: GeckoView? = null
  private var geckoSession: GeckoSession? = null
  private var geckoPort: WebExtension.Port? = null
  private var geckoUrl: String? = null
  private var geckoCanGoBack = false
  private lateinit var uploadDirectory: File
  private lateinit var statusView: TextView
  private lateinit var progressView: ProgressBar
  private var fileCallback: ValueCallback<Array<Uri>>? = null
  private var pendingSave: Uri? = null
  private var mediaRequest: Any? = null
  private var mediaOrigin: Uri? = null
  private var mediaCallback: ValueCallback<Boolean>? = null
  private var mediaPermissions: Array<String>? = null
  private var mediaPermissionPending = false
  private var failed = false
  private var browserStage = "waiting"
  private var systemMissing = ""
  private var darkSystemBars = false
  private var backCallback: OnBackInvokedCallback? = null

  private val browserTimeout = Runnable {
    val suffix = if (systemMissing.isEmpty()) "" else "\n系统 WebView 缺少：$systemMissing"
    showError("浏览器启动超时。请完全退出并重新打开 Coda Bot。$suffix", null)
  }

  private val startupTimeout = Runnable {
    synchronized(processLock) {
      val process = bunProcess
      if (stopping || failed || localOrigin != null || process == null || !process.isAlive) return@Runnable
      showError("Bun 启动超时（60 秒）。请通过 Logcat 查看 CODAMobile 日志。", null)
      stopBun()
    }
  }

  override fun onCreate(state: Bundle?) {
    super.onCreate(state)
    uploadDirectory = File(cacheDir, "browserUploads/${UUID.randomUUID()}")
    if (Build.VERSION.SDK_INT >= 30) {
      // 沉浸：页面铺到状态栏与小白条下方，透明系统栏露出页面背景，页面用 env(safe-area-inset-*) 避让。
      window.setDecorFitsSystemWindows(false)
      window.statusBarColor = Color.TRANSPARENT
      window.navigationBarColor = Color.TRANSPARENT
      window.isStatusBarContrastEnforced = false
      window.isNavigationBarContrastEnforced = false
      val attributes = window.attributes
      attributes.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
      window.attributes = attributes
    } else if (Build.VERSION.SDK_INT >= 28) {
      // ACT: Android 8–10 仍由系统留出系统栏，不做沉浸；需要时再按 systemUiVisibility 适配。
      val attributes = window.attributes
      attributes.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_NEVER
      window.attributes = attributes
    }
    root = FrameLayout(this)
    if (Build.VERSION.SDK_INT >= 30) {
      root.setOnApplyWindowInsetsListener { view, insets ->
        val safeTypes = WindowInsets.Type.displayCutout() or WindowInsets.Type.systemBars()
        val safe = insets.getInsets(safeTypes)
        val ime = insets.getInsets(WindowInsets.Type.ime()).bottom
        // 只为软键盘让出底部；系统栏与刘海交给页面安全区，原生启动与错误提示单独避让。
        view.setPadding(0, 0, 0, ime)
        (statusView.layoutParams as FrameLayout.LayoutParams).setMargins(safe.left, safe.top, safe.right, if (ime > 0) 0 else safe.bottom)
        statusView.requestLayout()
        val builder = WindowInsets.Builder(insets).setInsets(WindowInsets.Type.ime(), Insets.NONE)
        if (ime > 0) {
          // 键盘弹出时页面底边已在键盘上沿，再报告小白条高度会多出一段空白。
          val bars = insets.getInsets(WindowInsets.Type.systemBars())
          val cutout = insets.getInsets(WindowInsets.Type.displayCutout())
          builder.setInsets(WindowInsets.Type.systemBars(), Insets.of(bars.left, bars.top, bars.right, 0))
          builder.setInsets(WindowInsets.Type.displayCutout(), Insets.of(cutout.left, cutout.top, cutout.right, 0))
        }
        builder.build()
      }
    }
    statusView = TextView(this).apply {
      textSize = 16f
      setTextColor(Color.rgb(30, 41, 59))
      setBackgroundColor(Color.WHITE)
      gravity = Gravity.CENTER
      val padding = (24 * resources.displayMetrics.density).toInt()
      setPadding(padding, padding, padding, padding)
    }
    root.addView(statusView, FrameLayout.LayoutParams(-1, -1))
    progressView = ProgressBar(this).apply {
      indeterminateTintList = ColorStateList.valueOf(Color.rgb(64, 158, 255))
      contentDescription = "Loading Coda Bot"
    }
    val progressSize = (32 * resources.displayMetrics.density).toInt()
    root.addView(progressView, FrameLayout.LayoutParams(progressSize, progressSize, Gravity.CENTER))
    setContentView(root)
    applySystemBars(false)
    if (Build.VERSION.SDK_INT >= 33) {
      val callback = OnBackInvokedCallback { handleBackNavigation() }
      backCallback = callback
      onBackInvokedDispatcher.registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, callback)
    }
    initializeSystemWebView()
    Thread(::startBun, "mobileBun").start()
  }

  private fun initializeSystemWebView() {
    try {
      val view = WebView(this)
      webView = view
      CookieManager.getInstance().apply {
        setAcceptCookie(true)
        setAcceptThirdPartyCookies(view, true)
      }
      view.settings.apply {
        javaScriptEnabled = true
        domStorageEnabled = true
        allowFileAccess = false
        allowContentAccess = true
        useWideViewPort = true
        loadWithOverviewMode = true
        setSupportZoom(false)
        // 新窗口在当前 WebView 发起导航，统一交由下面的外链处理。
        setSupportMultipleWindows(false)
        javaScriptCanOpenWindowsAutomatically = true
      }
      view.webChromeClient = object : WebChromeClient() {
        override fun onPermissionRequest(request: PermissionRequest) {
          val resources = request.resources
          requestMedia(request, request.origin, resources) { allowed ->
            if (allowed == true) request.grant(resources) else request.deny()
          }
        }

        override fun onPermissionRequestCanceled(request: PermissionRequest) {
          cancelMedia(request)
        }

        override fun onShowFileChooser(
          webView: WebView,
          callback: ValueCallback<Array<Uri>>,
          params: FileChooserParams,
        ): Boolean {
          try {
            chooseFile(params.createIntent(), callback)
          } catch (_: Exception) {
            callback.onReceiveValue(null)
            Toast.makeText(this@mobileActivity, "Unable to open the file picker.", Toast.LENGTH_LONG).show()
          }
          return true
        }
      }
      view.webViewClient = object : WebViewClient() {
        override fun shouldOverrideUrlLoading(webView: WebView, request: WebResourceRequest): Boolean {
          return navigate(request.url, request.isForMainFrame)
        }

        override fun shouldInterceptRequest(webView: WebView, request: WebResourceRequest): WebResourceResponse? {
          if (allowRequest(request.url, request.isForMainFrame)) return null
          return WebResourceResponse("text/plain", "UTF-8", 403, "Forbidden", null, ByteArrayInputStream(ByteArray(0)))
        }

        override fun onPageFinished(webView: WebView, url: String?) {
          if (geckoSession == null) pageFinished(url)
        }

        override fun onReceivedError(webView: WebView, request: WebResourceRequest, error: WebResourceError) {
          if (request.isForMainFrame && geckoSession == null) {
            showError("Local page failed to load: ${error.description}", null)
          }
        }

        override fun onReceivedHttpError(webView: WebView, request: WebResourceRequest, response: WebResourceResponse) {
          if (request.isForMainFrame && geckoSession == null) {
            showError("Local page returned HTTP ${response.statusCode}.", null)
          }
        }
      }
      root.addView(view, 0, FrameLayout.LayoutParams(-1, -1))
    } catch (error: RuntimeException) {
      handleSystemWebViewError(error)
    } catch (error: LinkageError) {
      handleSystemWebViewError(error)
    }
  }

  private fun handleSystemWebViewError(error: Throwable) {
    systemMissing = "系统 WebView 无法初始化"
    Log.w("CODAMobile", systemMissing, error)
    webView?.destroy()
    webView = null
  }

  private fun chooseFile(intent: Intent, callback: ValueCallback<Array<Uri>>) {
    if (fileCallback != null || pendingSave != null) {
      callback.onReceiveValue(null)
      return
    }
    fileCallback = callback
    try {
      startActivityForResult(intent, 1)
    } catch (_: ActivityNotFoundException) {
      fileCallback = null
      callback.onReceiveValue(null)
      Toast.makeText(this, "No system file picker is available.", Toast.LENGTH_LONG).show()
    }
  }

  private fun navigate(uri: Uri?, mainFrame: Boolean): Boolean {
    if (uri == null) return true
    if (mainFrame && uri.scheme == "coda" && uri.host == "restart") {
      restartApp()
      return true
    }
    if (mainFrame && uri.scheme == "coda" && uri.host == "exit") {
      finish()
      return true
    }
    if (mainFrame && uri.scheme == "coda" && uri.host == "save") {
      requestSave(uri)
      return true
    }
    if (mainFrame && uri.scheme == "coda" && uri.host == "systemBars") {
      applySystemBars(uri.getQueryParameter("dark") == "1")
      return true
    }
    if (isLocalOrigin(uri)) return false
    if (uri.scheme == "https" || uri.scheme == "http") {
      if (!mainFrame) return false
      if (uri.host == "challenges.cloudflare.com") return true
      try {
        startActivity(Intent(Intent.ACTION_VIEW, uri))
      } catch (_: ActivityNotFoundException) {
        Toast.makeText(this, "No browser is available to open this link.", Toast.LENGTH_LONG).show()
      }
    }
    return true
  }

  private fun allowRequest(uri: Uri?, mainFrame: Boolean): Boolean {
    val scheme = uri?.scheme
    return isLocalOrigin(uri) || (
      !mainFrame && (scheme == "http" || scheme == "https" || scheme == "data" || scheme == "blob")
    )
  }

  private fun browserUrl(): String? {
    return if (geckoSession == null) webView?.url else geckoUrl
  }

  private fun isLocalPage(): Boolean {
    if (stopping || failed || isDestroyed) return false
    val url = browserUrl() ?: return false
    return isLocalOrigin(Uri.parse(url))
  }

  private fun requestMedia(
    request: Any,
    origin: Uri?,
    resources: Array<out String?>?,
    callback: ValueCallback<Boolean>,
  ) {
    val permissions = ArrayList<String>()
    if (resources != null) {
      for (resource in resources) {
        when (resource) {
          PermissionRequest.RESOURCE_VIDEO_CAPTURE -> permissions.add(Manifest.permission.CAMERA)
          PermissionRequest.RESOURCE_AUDIO_CAPTURE -> permissions.add(Manifest.permission.RECORD_AUDIO)
          else -> {
            callback.onReceiveValue(false)
            return
          }
        }
      }
    }
    if (permissions.isEmpty() || !isLocalOrigin(origin) || !isLocalPage() || mediaRequest != null || mediaPermissionPending) {
      callback.onReceiveValue(false)
      return
    }
    val missing = permissions
      .filter { checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
      .distinct()
      .toTypedArray()
    if (missing.isEmpty()) {
      callback.onReceiveValue(true)
      return
    }
    mediaRequest = request
    mediaOrigin = origin
    mediaCallback = callback
    mediaPermissions = permissions.toTypedArray()
    mediaPermissionPending = true
    try {
      requestPermissions(missing, 3)
    } catch (error: RuntimeException) {
      mediaPermissionPending = false
      finishMedia(false)
      Log.w("CODAMobile", "Unable to request media permission", error)
    }
  }

  private fun cancelMedia(request: Any) {
    if (mediaRequest !== request) return
    mediaRequest = null
    mediaOrigin = null
    mediaCallback = null
    mediaPermissions = null
  }

  private fun finishMedia(allowed: Boolean) {
    val callback = mediaCallback
    val origin = mediaOrigin
    val permissions = mediaPermissions
    mediaRequest = null
    mediaOrigin = null
    mediaCallback = null
    mediaPermissions = null
    var granted = allowed && isLocalOrigin(origin) && isLocalPage() && permissions != null
    if (permissions != null) {
      for (permission in permissions) {
        if (checkSelfPermission(permission) != PackageManager.PERMISSION_GRANTED) granted = false
      }
    }
    callback?.onReceiveValue(granted)
  }

  override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<String>, grantResults: IntArray) {
    super.onRequestPermissionsResult(requestCode, permissions, grantResults)
    if (requestCode != 3) return
    mediaPermissionPending = false
    var granted = grantResults.isNotEmpty()
    for (result in grantResults) {
      if (result != PackageManager.PERMISSION_GRANTED) granted = false
    }
    finishMedia(granted)
  }

  private fun restartApp() {
    if (!isLocalPage() || isFinishing) return
    val process: Process?
    synchronized(processLock) {
      if (stopping) return
      process = bunProcess
      stopBun()
    }
    finishMedia(false)
    mainHandler.removeCallbacks(browserTimeout)
    browserStage = "restarting"
    statusView.visibility = View.VISIBLE
    progressView.visibility = View.VISIBLE
    Thread({
      try {
        if (process != null && !process.waitFor(5, TimeUnit.SECONDS)) {
          throw IOException("The previous Bun service did not stop.")
        }
        mainHandler.post {
          if (!isDestroyed && !isFinishing) recreate()
        }
      } catch (error: InterruptedException) {
        Thread.currentThread().interrupt()
        showError("Unable to restart Coda Bot: interrupted while stopping Bun.", error)
      } catch (error: IOException) {
        showError("Unable to restart Coda Bot: ${error.message}", error)
      }
    }, "mobileRestart").start()
  }

  private fun loadBrowserUrl(url: String) {
    val session = geckoSession
    if (session == null) webView?.loadUrl(url) else session.loadUri(url)
  }

  private fun probeBrowser() {
    val origin = localOrigin ?: return
    if (webView == null) {
      startGecko()
      return
    }
    browserStage = "systemProbe"
    mainHandler.removeCallbacks(browserTimeout)
    mainHandler.postDelayed(browserTimeout, 30000)
    loadBrowserUrl(origin.buildUpon().appendQueryParameter("probe", "1").build().toString())
  }

  private fun pageFinished(url: String?) {
    if (stopping || failed || url == null || !isLocalOrigin(Uri.parse(url))) return
    val page = Uri.parse(url)
    if (browserStage == "page") {
      if (page.path != "/" || page.getQueryParameter("probe") != null || page.getQueryParameter("token") != null) return
      browserStage = "ready"
      mainHandler.removeCallbacks(browserTimeout)
      val session = geckoSession
      if (session == null) webView?.clearHistory() else session.purgeHistory()
      statusView.visibility = View.GONE
      progressView.visibility = View.GONE
      return
    }
    if (browserStage != "systemProbe" || page.getQueryParameter("probe") != "1" || page.getQueryParameter("token") != null) return
    webView?.evaluateJavascript("JSON.stringify(window.codaBrowserProbe)") { value ->
      if (stopping || failed || browserStage != "systemProbe") return@evaluateJavascript
      try {
        val decoded = JSONTokener(value ?: "null").nextValue()
        if (decoded !is String) throw IOException("Missing browser probe result.")
        browserProbed(JSONObject(decoded), false)
      } catch (error: Exception) {
        systemMissing = "系统 WebView 无法完成能力检测"
        Log.w("CODAMobile", systemMissing, error)
        startGecko()
      }
    }
  }

  private fun browserProbed(result: JSONObject, gecko: Boolean) {
    val expectedStage = if (gecko) "geckoProbe" else "systemProbe"
    if (stopping || failed || browserStage != expectedStage) return
    val origin = localOrigin ?: throw IOException("Missing local origin.")
    val missing = result.getJSONArray("missing")
    val userAgent = result.opt("userAgent")
    if (userAgent !is String || userAgent.isEmpty()) throw IOException("Invalid browser probe user agent.")
    val names = StringBuilder()
    for (index in 0 until missing.length()) {
      val name = missing.get(index)
      if (name !is String || name.isEmpty()) throw IOException("Invalid browser probe feature.")
      if (names.isNotEmpty()) names.append(", ")
      names.append(name)
    }
    mainHandler.removeCallbacks(browserTimeout)
    if (missing.length() > 0) {
      if (gecko) {
        showError("内置 GeckoView 缺少所需能力：$names。请更新 Coda Bot。\n系统 WebView 缺少：$systemMissing", null)
      } else {
        systemMissing = names.toString()
        Log.w("CODAMobile", "System WebView missing: $systemMissing")
        startGecko()
      }
      return
    }
    browserStage = "page"
    Log.i("CODAMobile", "${if (gecko) "GeckoView" else "System WebView"} capability check passed: $userAgent")
    mainHandler.postDelayed(browserTimeout, 30000)
    loadBrowserUrl("http://127.0.0.1:${origin.port}/?mobile=1${if (gecko) "&engine=gecko" else ""}")
  }

  private fun showProgress(message: String) {
    if (stopping || failed) return
    statusView.text = message
    statusView.gravity = Gravity.CENTER
    val padding = (24 * resources.displayMetrics.density).toInt()
    statusView.setPadding(padding, padding, padding, padding * 5)
    statusView.visibility = View.VISIBLE
    progressView.visibility = View.VISIBLE
  }

  private fun startGecko() {
    if (geckoSession != null || stopping || failed) return
    browserStage = "geckoProbe"
    mainHandler.removeCallbacks(browserTimeout)
    mainHandler.postDelayed(browserTimeout, 60000)
    webView?.let {
      it.stopLoading()
      it.visibility = View.GONE
    }
    showProgress("正在启用内置 GeckoView 浏览器内核…")
    try {
      // ACT: Runtime 随进程复用；Activity 重建只替换 Session，保留应用内重启能力。
      val runtime = geckoRuntime ?: GeckoRuntime.create(
        applicationContext,
        GeckoRuntimeSettings.Builder()
          .remoteDebuggingEnabled((applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE) != 0)
          .build(),
      ).also { geckoRuntime = it }
      val session = GeckoSession()
      geckoSession = session
      session.navigationDelegate = object : GeckoSession.NavigationDelegate {
        override fun onLocationChange(
          session: GeckoSession,
          url: String?,
          permissions: MutableList<GeckoSession.PermissionDelegate.ContentPermission>,
          hasUserGesture: Boolean,
        ) {
          geckoUrl = url
          if (url == null || !isLocalOrigin(Uri.parse(url))) finishMedia(false)
        }

        override fun onCanGoBack(session: GeckoSession, canGoBack: Boolean) {
          geckoCanGoBack = canGoBack
        }

        override fun onLoadRequest(
          session: GeckoSession,
          request: GeckoSession.NavigationDelegate.LoadRequest,
        ): GeckoResult<AllowOrDeny> {
          return GeckoResult.fromValue(if (navigate(Uri.parse(request.uri), true)) AllowOrDeny.DENY else AllowOrDeny.ALLOW)
        }

        override fun onSubframeLoadRequest(
          session: GeckoSession,
          request: GeckoSession.NavigationDelegate.LoadRequest,
        ): GeckoResult<AllowOrDeny> {
          return GeckoResult.fromValue(if (allowRequest(Uri.parse(request.uri), false)) AllowOrDeny.ALLOW else AllowOrDeny.DENY)
        }

        override fun onNewSession(session: GeckoSession, uri: String): GeckoResult<GeckoSession>? {
          if (!navigate(Uri.parse(uri), true)) session.loadUri(uri)
          return null
        }

        override fun onLoadError(session: GeckoSession, uri: String?, error: WebRequestError): GeckoResult<String>? {
          if (uri != null && isLocalOrigin(Uri.parse(uri))) {
            showError("GeckoView 加载本地页面失败：$error", null)
          }
          return GeckoResult.fromValue(null)
        }
      }
      session.progressDelegate = object : GeckoSession.ProgressDelegate {
        override fun onPageStop(session: GeckoSession, success: Boolean) {
          if (success) pageFinished(geckoUrl)
        }
      }
      session.contentDelegate = object : GeckoSession.ContentDelegate {
        override fun onCrash(session: GeckoSession) {
          showError("GeckoView 渲染进程已崩溃。请完全退出并重新打开 Coda Bot。", null)
        }

        override fun onKill(session: GeckoSession) {
          showError("GeckoView 渲染进程被系统终止。请释放内存后重新打开 Coda Bot。", null)
        }
      }
      session.permissionDelegate = object : GeckoSession.PermissionDelegate {
        override fun onAndroidPermissionsRequest(
          session: GeckoSession,
          permissions: Array<out String>?,
          callback: GeckoSession.PermissionDelegate.Callback,
        ) {
          val resources = ArrayList<String>()
          if (permissions != null) {
            for (permission in permissions) {
              when (permission) {
                Manifest.permission.CAMERA -> resources.add(PermissionRequest.RESOURCE_VIDEO_CAPTURE)
                Manifest.permission.RECORD_AUDIO -> resources.add(PermissionRequest.RESOURCE_AUDIO_CAPTURE)
                else -> {
                  callback.reject()
                  return
                }
              }
            }
          }
          requestMedia(callback, geckoUrl?.let(Uri::parse), resources.toTypedArray()) { allowed ->
            if (allowed == true) callback.grant() else callback.reject()
          }
        }

        override fun onMediaPermissionRequest(
          session: GeckoSession,
          uri: String,
          video: Array<out GeckoSession.PermissionDelegate.MediaSource>?,
          audio: Array<out GeckoSession.PermissionDelegate.MediaSource>?,
          callback: GeckoSession.PermissionDelegate.MediaCallback,
        ) {
          val camera = video?.firstOrNull { it.source == GeckoSession.PermissionDelegate.MediaSource.SOURCE_CAMERA }
          val microphone = audio?.firstOrNull { it.source == GeckoSession.PermissionDelegate.MediaSource.SOURCE_MICROPHONE }
          if ((video != null && camera == null) || (audio != null && microphone == null) || (camera == null && microphone == null)) {
            callback.reject()
            return
          }
          val resources = ArrayList<String>()
          if (camera != null) resources.add(PermissionRequest.RESOURCE_VIDEO_CAPTURE)
          if (microphone != null) resources.add(PermissionRequest.RESOURCE_AUDIO_CAPTURE)
          requestMedia(callback, Uri.parse(uri), resources.toTypedArray()) { allowed ->
            if (allowed == true) callback.grant(camera, microphone) else callback.reject()
          }
        }
      }
      session.promptDelegate = object : GeckoSession.PromptDelegate {
        override fun onFilePrompt(
          session: GeckoSession,
          prompt: GeckoSession.PromptDelegate.FilePrompt,
        ): GeckoResult<GeckoSession.PromptDelegate.PromptResponse> {
          if (!isLocalPage() || prompt.type == GeckoSession.PromptDelegate.FilePrompt.Type.FOLDER) {
            return GeckoResult.fromValue(prompt.dismiss())
          }
          val result = GeckoResult<GeckoSession.PromptDelegate.PromptResponse>()
          val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*")
          intent.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, prompt.type == GeckoSession.PromptDelegate.FilePrompt.Type.MULTIPLE)
          val mimeTypes = prompt.mimeTypes
          if (!mimeTypes.isNullOrEmpty()) intent.putExtra(Intent.EXTRA_MIME_TYPES, mimeTypes)
          val callback = ValueCallback<Array<Uri>> { files -> confirmGeckoFiles(prompt, result, files) }
          prompt.setDelegate(object : GeckoSession.PromptDelegate.PromptInstanceDelegate {
            override fun onPromptDismiss(dismissed: GeckoSession.PromptDelegate.BasePrompt) {
              if (fileCallback === callback) fileCallback = null
              callback.onReceiveValue(null)
            }
          })
          chooseFile(intent, callback)
          return result
        }
      }
      val view = GeckoView(this)
      geckoView = view
      root.addView(view, 0, FrameLayout.LayoutParams(-1, -1))
      session.open(runtime)
      view.setSession(session)
      runtime.webExtensionController.ensureBuiltIn("resource://android/assets/browserBridge/", "browserBridge@coda").accept(
        { extension ->
          if (stopping || failed || isDestroyed || extension == null) return@accept
          session.webExtensionController.setMessageDelegate(
            extension,
            object : WebExtension.MessageDelegate {
              override fun onConnect(port: WebExtension.Port) {
                val sender = port.sender
                if (
                  stopping ||
                  failed ||
                  sender.session !== geckoSession ||
                  !sender.isTopLevel ||
                  sender.environmentType != WebExtension.MessageSender.ENV_TYPE_CONTENT_SCRIPT ||
                  !isLocalOrigin(Uri.parse(sender.url))
                ) {
                  port.disconnect()
                  return
                }
                geckoPort = port
                port.setDelegate(object : WebExtension.PortDelegate {
                  override fun onPortMessage(message: Any, source: WebExtension.Port) {
                    if (stopping || failed || source !== geckoPort || message !is JSONObject) return
                    if (message.optString("type") != "probe") return
                    val page = Uri.parse(source.sender.url)
                    if (page.getQueryParameter("probe") != "1" || page.getQueryParameter("token") != null) return
                    try {
                      browserProbed(message.getJSONObject("result"), true)
                    } catch (error: Exception) {
                      showError("无法验证内置 GeckoView 的能力：${error.message}", error)
                    }
                  }

                  override fun onDisconnect(source: WebExtension.Port) {
                    if (geckoPort === source) geckoPort = null
                  }
                })
              }
            },
            "coda",
          )
          val origin = localOrigin ?: return@accept
          loadBrowserUrl(origin.buildUpon().appendQueryParameter("probe", "1").appendQueryParameter("engine", "gecko").build().toString())
        },
        { error ->
          showError("无法初始化 GeckoView 原生通信：${error?.message}", IOException(error))
        },
      )
    } catch (error: RuntimeException) {
      showError("无法启用内置 GeckoView：${error.message}。请更新 Coda Bot 或系统 WebView。\n系统 WebView 缺少：$systemMissing", IOException(error))
    } catch (error: LinkageError) {
      showError("无法启用内置 GeckoView：${error.message}。请更新 Coda Bot 或系统 WebView。\n系统 WebView 缺少：$systemMissing", IOException(error))
    }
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

  private fun confirmGeckoFiles(
    prompt: GeckoSession.PromptDelegate.FilePrompt,
    result: GeckoResult<GeckoSession.PromptDelegate.PromptResponse>,
    files: Array<Uri>?,
  ) {
    if (prompt.isComplete) return
    if (files.isNullOrEmpty() || (prompt.type == GeckoSession.PromptDelegate.FilePrompt.Type.SINGLE && files.size != 1)) {
      result.complete(prompt.dismiss())
      return
    }
    // ACT: Gecko 需要实际文件路径；系统 content URI 先复制到专属缓存，关闭 Activity 后清理。
    Thread({
      try {
        val selected = Array(files.size) { index ->
          if (stopping) throw IOException("文件读取已取消")
          var name = "upload"
          contentResolver.query(files[index], arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
            if (cursor.moveToFirst() && !cursor.isNull(0)) {
              name = cursor.getString(0) ?: "upload"
            }
          }
          name = name.replace(invalidNameRegex, "_")
          if (name.isEmpty() || name == "." || name == "..") name = "upload"
          val directory = File(uploadDirectory, UUID.randomUUID().toString())
          if (!directory.mkdirs()) throw IOException("无法创建文件缓存")
          val file = File(directory, name)
          val input = contentResolver.openInputStream(files[index]) ?: throw IOException("无法读取选中的文件")
          input.use { inputStream ->
            FileOutputStream(file).use { outputStream ->
              mobilePayload.copyStream(inputStream, outputStream)
            }
          }
          Uri.fromFile(file)
        }
        mainHandler.post {
          if (prompt.isComplete) return@post
          result.complete(if (stopping || failed || !isLocalPage()) prompt.dismiss() else prompt.confirm(this, selected))
        }
      } catch (error: Exception) {
        Log.w("CODAMobile", "读取导入文件失败", error)
        mainHandler.post {
          if (prompt.isComplete) return@post
          result.complete(prompt.dismiss())
          if (!stopping) Toast.makeText(this, "无法读取选中的文件：${error.message}", Toast.LENGTH_LONG).show()
        }
      } finally {
        if (stopping) {
          try {
            mobilePayload.removeProgramDirectory(uploadDirectory)
          } catch (error: IOException) {
            Log.w("CODAMobile", "清理文件缓存失败", error)
          }
        }
      }
    }, "mobileImport").start()
  }

  private fun startBun() {
    try {
      val appDirectory = mobilePayload.prepareLocked(this) { stopping } ?: return
      val nativeDirectory = applicationInfo.nativeLibraryDir
      val runtime = File(nativeDirectory, "libbun.so")
      if (!runtime.canExecute()) throw IOException("APK 中缺少可执行 Bun：$runtime")
      val builder = ProcessBuilder(runtime.absolutePath, "--no-orphans", File(appDirectory, "server.js").absolutePath)
      builder.directory(appDirectory).redirectErrorStream(true)
      val env = builder.environment()
      env["CODA_MOBILE_DATA_DIR"] = File(filesDir, "data").absolutePath
      env["CODA_MOBILE_DEVICE_NAME"] = "${Build.MANUFACTURER} ${Build.MODEL}".trim()
      env["TMPDIR"] = cacheDir.absolutePath
      env["HOME"] = filesDir.absolutePath
      env["SHELL"] = "/system/bin/sh"
      val oldPath = env["PATH"]
      env["PATH"] = "$nativeDirectory:${oldPath ?: "/system/bin"}"
      val process: Process
      synchronized(processLock) {
        if (stopping) return
        process = builder.start()
        bunProcess = process
        mainHandler.postDelayed(startupTimeout, 60000)
      }
      val outputTail = StringBuilder()
      val readerThread = Thread({
        try {
          BufferedReader(InputStreamReader(process.inputStream, StandardCharsets.UTF_8)).use { reader ->
            while (true) {
              val line = reader.readLine() ?: break
              if (!line.startsWith("CODA_MOBILE_URL=")) {
                Log.i("CODAMobile", line)
                // 压缩源码上下文保留在 Logcat，避免淹没错误页面中的原因与堆栈。
                if (sourceLineRegex.matches(line)) continue
                synchronized(outputTail) {
                  outputTail.append(line, maxOf(0, line.length - 8191), line.length).append('\n')
                  if (outputTail.length > 8192) outputTail.delete(0, outputTail.length - 8192)
                }
                continue
              }
              val url = Uri.parse(line.substring("CODA_MOBILE_URL=".length))
              val token = url.getQueryParameter("token")
              if (
                url.scheme != "http" ||
                url.host != "127.0.0.1" ||
                url.userInfo != null ||
                url.port < 1 ||
                url.port > 65535 ||
                url.path != "/" ||
                token.isNullOrEmpty()
              ) {
                throw IOException("Bun 返回了无效的本地服务地址")
              }
              synchronized(processLock) {
                if (stopping || localOrigin != null || !process.isAlive) continue
                localOrigin = url
                mainHandler.removeCallbacks(startupTimeout)
                Log.i("CODAMobile", "Bun ready on port ${url.port}")
                mainHandler.post {
                  synchronized(processLock) {
                    if (!stopping && !failed && process.isAlive) probeBrowser()
                  }
                }
              }
            }
          }
        } catch (error: Exception) {
          if (!stopping && process.isAlive) {
            showError("读取本地 Bun 服务日志失败：${error.message}", error)
            stopBun()
          }
        }
      }, "mobileBunOutput")
      readerThread.start()
      val exitCode = process.waitFor()
      mainHandler.removeCallbacks(startupTimeout)
      if (!stopping) {
        stopBun()
        // ACT: 子进程可能继承输出管道，退出提示最多等待 200ms 排空日志。
        try {
          readerThread.join(200)
        } catch (_: InterruptedException) {
          Thread.currentThread().interrupt()
        }
        val output = synchronized(outputTail) { outputTail.toString().trim() }
        val suffix = if (output.isEmpty()) "。请通过 Logcat 查看 CODAMobile 日志。" else "\n\n$output"
        showError("Bun 已退出，退出码：$exitCode$suffix", null)
      }
    } catch (error: Exception) {
      if (!stopping) showError("无法启动本地 Bun 服务：${error.message}", error)
      stopBun()
    }
  }

  private fun requestSave(request: Uri) {
    val requestId = request.getQueryParameter("requestId")
    val url = request.getQueryParameter("url")
    val fileName = request.getQueryParameter("fileName")
    val source = url?.let(Uri::parse)
    val currentUrl = browserUrl()
    if (currentUrl == null || !isLocalOrigin(Uri.parse(currentUrl)) || requestId == null || !uuidRegex.matches(requestId)) return
    val encodedPath = source?.encodedPath
    if (
      !isLocalOrigin(source) ||
      source?.query != null ||
      source?.fragment != null ||
      encodedPath == null ||
      !exportPathRegex.matches(encodedPath) ||
      fileName == null ||
      fileName.trim().isEmpty() ||
      fileName.length > 255 ||
      invalidNameRegex.containsMatchIn(fileName)
    ) {
      notifySave(requestId, false, "无效的导出请求")
      return
    }
    if (pendingSave != null || fileCallback != null) {
      finishSave(request, null, "请先完成当前文件选择")
      return
    }
    pendingSave = request
    val intent = Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE)
    intent.putExtra(
      DocumentsContract.EXTRA_INITIAL_URI,
      DocumentsContract.buildDocumentUri("com.android.externalstorage.documents", "primary:Download"),
    )
    val extension = if (fileName.contains(".")) fileName.substringAfterLast('.').lowercase(Locale.ROOT) else ""
    val mimeType = MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension) ?: "application/octet-stream"
    intent.setType(mimeType).putExtra(Intent.EXTRA_TITLE, fileName)
    try {
      startActivityForResult(intent, 2)
    } catch (_: ActivityNotFoundException) {
      pendingSave = null
      finishSave(request, null, "未找到系统文件保存器")
    }
  }

  private fun finishSave(request: Uri, destination: Uri?, failure: String?) {
    val url = request.getQueryParameter("url") ?: return
    val cookie = "codaMobile=${localOrigin?.getQueryParameter("token")}"
    Thread({
      var saved = false
      var errorMessage = failure
      try {
        if (destination != null) {
          if (destination.scheme != "content") throw IOException("系统返回了无效的保存位置")
          val connection = mobilePayload.openExport(url, cookie, "GET")
          try {
            if (connection.responseCode != 200) throw IOException("读取导出文件失败（HTTP ${connection.responseCode}）")
            connection.inputStream.use { input ->
              val output = contentResolver.openOutputStream(destination, "w") ?: throw IOException("无法打开保存位置")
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
          val cleanup = mobilePayload.openExport(url, cookie, "DELETE")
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
      val requestId = request.getQueryParameter("requestId") ?: return@Thread
      notifySave(requestId, saved, errorMessage)
    }, "mobileExport").start()
  }

  private fun notifySave(requestId: String, saved: Boolean, error: String?) {
    val detail = HashMap<String, Any>()
    detail["requestId"] = requestId
    detail["saved"] = saved
    if (error != null) detail["error"] = error
    mainHandler.post {
      if (!isLocalPage()) return@post
      val port = geckoPort
      if (geckoSession == null) {
        webView?.evaluateJavascript(
          "window.dispatchEvent(new CustomEvent('coda:mobile-save',{detail:${JSONObject(detail as Map<*, *>)}}))",
          null,
        )
      } else if (port != null) {
        val message = HashMap<String, Any>()
        message["type"] = "save"
        message["detail"] = JSONObject(detail as Map<*, *>)
        try {
          port.postMessage(JSONObject(message as Map<*, *>))
        } catch (sendError: RuntimeException) {
          showError("无法返回文件保存结果：${sendError.message}", sendError)
        }
      } else {
        showError("GeckoView 原生通信已断开。请重新打开 Coda Bot。", null)
      }
    }
  }

  override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
    super.onActivityResult(requestCode, resultCode, data)
    val currentFileCallback = fileCallback
    if (requestCode == 1 && currentFileCallback != null) {
      var files: Array<Uri>? = null
      if (resultCode == RESULT_OK && data != null) {
        val clipData = data.clipData
        val dataUri = data.data
        if (clipData != null) {
          val uris = ArrayList<Uri>(clipData.itemCount)
          for (index in 0 until clipData.itemCount) {
            val uri = clipData.getItemAt(index).uri
            if (uri != null) uris.add(uri)
          }
          files = uris.toTypedArray()
        } else if (dataUri != null) {
          files = arrayOf(dataUri)
        }
      }
      if (files != null && files.any { it.scheme != "content" }) {
        files = null
        Toast.makeText(this, "请选择系统文件选择器提供的文件", Toast.LENGTH_LONG).show()
      }
      fileCallback = null
      currentFileCallback.onReceiveValue(files)
    }
    val currentPendingSave = pendingSave
    if (requestCode == 2 && currentPendingSave != null) {
      pendingSave = null
      finishSave(currentPendingSave, if (resultCode == RESULT_OK) data?.data else null, null)
    }
  }

  private fun showError(message: String, error: Exception?) {
    mainHandler.removeCallbacks(startupTimeout)
    mainHandler.removeCallbacks(browserTimeout)
    mainHandler.post {
      if (isDestroyed || failed) return@post
      failed = true
      browserStage = "error"
      Log.e("CODAMobile", message, error)
      progressView.visibility = View.GONE
      statusView.gravity = Gravity.TOP or Gravity.START
      val padding = (24 * resources.displayMetrics.density).toInt()
      statusView.setPadding(padding, padding, padding, padding)
      statusView.movementMethod = ScrollingMovementMethod()
      statusView.text = message
      statusView.visibility = View.VISIBLE
    }
  }

  private fun stopBun() {
    synchronized(processLock) {
      stopping = true
      mainHandler.removeCallbacks(startupTimeout)
      val process = bunProcess ?: return
      bunProcess = null
      if (!process.isAlive) return
      process.destroy()
      Thread({
        try {
          if (!process.waitFor(2, TimeUnit.SECONDS)) process.destroyForcibly()
        } catch (_: InterruptedException) {
          Thread.currentThread().interrupt()
          process.destroyForcibly()
        }
      }, "mobileBunStop").start()
    }
  }

  // 系统栏透明后图标颜色跟随页面主题，避免浅色页面上出现白色图标。
  private fun applySystemBars(dark: Boolean) {
    darkSystemBars = dark
    if (Build.VERSION.SDK_INT < 30) return
    val light = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
    window.decorView.windowInsetsController?.setSystemBarsAppearance(if (dark) 0 else light, light)
  }

  @Suppress("DEPRECATION")
  override fun onWindowFocusChanged(hasFocus: Boolean) {
    super.onWindowFocusChanged(hasFocus)
    if (!hasFocus) return
    if (Build.VERSION.SDK_INT >= 30) {
      window.setDecorFitsSystemWindows(false)
      val controller = window.decorView.windowInsetsController ?: return
      controller.show(WindowInsets.Type.systemBars())
      applySystemBars(darkSystemBars)
    } else {
      @Suppress("DEPRECATION")
      window.decorView.systemUiVisibility = View.SYSTEM_UI_FLAG_LAYOUT_STABLE
    }
  }

  private fun handleBackNavigation() {
    val session = geckoSession
    val view = webView
    if (!isLocalPage() || browserStage != "ready") {
      finish()
      return
    }
    if (session != null) {
      val port = geckoPort
      if (port != null) {
        try {
          val message = HashMap<String, Any>()
          message["type"] = "back"
          port.postMessage(JSONObject(message as Map<*, *>))
          return
        } catch (_: RuntimeException) {}
      }
      if (geckoCanGoBack) session.goBack() else finish()
      return
    }
    if (view == null) {
      finish()
      return
    }
    view.evaluateJavascript("Boolean(typeof window.codaHandleBack==='function'&&window.codaHandleBack())") { value ->
      if (value == "true") return@evaluateJavascript
      if (view.canGoBack()) view.goBack() else finish()
    }
  }

  override fun dispatchKeyEvent(event: KeyEvent): Boolean {
    if (event.keyCode == KeyEvent.KEYCODE_BACK) {
      if (event.action == KeyEvent.ACTION_UP && !event.isCanceled) {
        handleBackNavigation()
      }
      return true
    }
    return super.dispatchKeyEvent(event)
  }

  @Deprecated("Deprecated in Java")
  override fun onBackPressed() {
    handleBackNavigation()
  }

  override fun onDestroy() {
    if (Build.VERSION.SDK_INT >= 33) {
      backCallback?.let { onBackInvokedDispatcher.unregisterOnBackInvokedCallback(it) }
      backCallback = null
    }
    // ACT: 当前版本仅随 Activity 运行；后台长任务需另行接入前台服务。
    finishMedia(false)
    mediaPermissionPending = false
    fileCallback?.onReceiveValue(null)
    fileCallback = null
    pendingSave?.let { finishSave(it, null, null) }
    pendingSave = null
    stopBun()
    mainHandler.removeCallbacksAndMessages(null)
    geckoPort?.disconnect()
    geckoPort = null
    webView?.destroy()
    geckoView?.releaseSession()
    geckoSession?.close()
    Thread({
      try {
        mobilePayload.removeProgramDirectory(uploadDirectory)
      } catch (error: IOException) {
        Log.w("CODAMobile", "清理文件缓存失败", error)
      }
    }, "mobileImportCleanup").start()
    super.onDestroy()
  }
}
