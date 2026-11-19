package com.coda.mobile

import android.Manifest
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.Insets
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.DocumentsContract
import android.content.res.Configuration
import android.graphics.Typeface
import android.text.SpannableStringBuilder
import android.text.Spanned
import android.text.style.ForegroundColorSpan
import android.text.style.RelativeSizeSpan
import android.text.style.StyleSpan
import android.text.style.TypefaceSpan
import android.util.Log
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.KeyEvent
import android.view.View
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import android.webkit.CookieManager
import android.webkit.JavascriptInterface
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
import android.window.OnBackInvokedCallback
import android.window.OnBackInvokedDispatcher
import java.io.ByteArrayInputStream
import java.io.IOException
import java.util.Locale
import org.json.JSONObject
import org.json.JSONTokener

class mobileActivity : Activity() {
  companion object {
    private val uuidRegex = Regex("^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$")
    private val exportPathRegex = Regex("^/api/mobile/exports/[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$")
    private val invalidNameRegex = Regex("[\\\\/\\x00-\\x1f]")
    private var notificationPermissionRequested = false
  }

  private val mainHandler = Handler(Looper.getMainLooper())

  @Volatile private var localOrigin: Uri? = null
  private lateinit var root: FrameLayout
  private var webView: WebView? = null
  private lateinit var statusView: TextView
  private lateinit var progressView: ProgressBar
  private var fileCallback: ValueCallback<Array<Uri>>? = null
  private var pendingSave: Uri? = null
  private var mediaRequest: Any? = null
  private var mediaOrigin: Uri? = null
  private var mediaCallback: ValueCallback<Boolean>? = null
  private var mediaPermissions: Array<String>? = null
  private var mediaPermissionPending = false
  private var restarting = false
  private var failed = false
  private var browserStage = "waiting"
  private var systemMissing = ""
  private var darkSystemBars = false
  private var backCallback: OnBackInvokedCallback? = null
  private var lastHapticAt = 0L

  private val browserTimeout = Runnable {
    val suffix = if (systemMissing.isEmpty()) "" else "\n系统 WebView 缺少：$systemMissing"
    showError("浏览器启动超时。请前往应用商店更新「Android System WebView」或 Chrome 浏览器后重新打开 Coda Bot。$suffix", null, false)
  }

  private val bunListener = object : mobileService.listener {
    override fun onBunReady(origin: Uri) {
      if (restarting || failed || isDestroyed) return
      localOrigin = origin
      probeBrowser()
    }

    override fun onBunError(message: String, error: Exception?) {
      showError(message, error)
    }

    override fun onActivityCountChanged(count: Int) {
      if (count <= 0 || Build.VERSION.SDK_INT < 33 || notificationPermissionRequested || isDestroyed || isFinishing) return
      notificationPermissionRequested = true
      if (checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED) return
      try {
        requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 4)
      } catch (error: RuntimeException) {
        Log.w("CODAMobile", "Unable to request notification permission", error)
      }
    }
  }

  override fun onCreate(state: Bundle?) {
    super.onCreate(state)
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
    mobileService.attachActivity(this, bunListener)
  }

  override fun onResume() {
    super.onResume()
    mobileService.resumeActivity(this)
  }

  override fun onPause() {
    mobileService.pauseActivity()
    super.onPause()
  }

  private fun initializeSystemWebView() {
    try {
      val view = WebView(this).apply {
        setBackgroundColor(Color.WHITE)
        overScrollMode = View.OVER_SCROLL_NEVER
        isVerticalScrollBarEnabled = false
        isHorizontalScrollBarEnabled = false
      }
      webView = view
      // 页面经 window.codaNative.haptic(kind) 请求触感反馈。子框架也能调用，所以只接受白名单、不返回任何信息并在原生侧限频。
      view.addJavascriptInterface(object {
        @JavascriptInterface
        fun haptic(kind: String) {
          mainHandler.post { performHaptic(kind) }
        }
      }, "codaNative")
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
          pageFinished(url)
        }

        override fun onReceivedError(webView: WebView, request: WebResourceRequest, error: WebResourceError) {
          if (request.isForMainFrame) {
            showError("Local page failed to load: ${error.description}", null)
          }
        }

        override fun onReceivedHttpError(webView: WebView, request: WebResourceRequest, response: WebResourceResponse) {
          if (request.isForMainFrame) {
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
    showWebViewError(systemMissing, error as? Exception ?: IOException(error))
  }

  private fun showWebViewError(reason: String, error: Exception?) {
    showError(
      "请前往应用商店更新「Android System WebView」或 Chrome 浏览器后重新打开 Coda Bot。\n系统 WebView 不可用：$reason",
      error,
      false,
    )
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
    return webView?.url
  }

  private fun isLocalPage(): Boolean {
    if (restarting || failed || isDestroyed) return false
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
    if (!isLocalPage() || isFinishing || restarting) return
    restarting = true
    localOrigin = null
    finishMedia(false)
    mainHandler.removeCallbacks(browserTimeout)
    browserStage = "restarting"
    statusView.visibility = View.VISIBLE
    progressView.visibility = View.VISIBLE
    mobileService.restartBun(
      this,
      onRestarted = {
        if (!isDestroyed && !isFinishing) recreate()
      },
      onError = { message, error ->
        showError(message, error)
      },
    )
  }

  private fun loadBrowserUrl(url: String) {
    webView?.loadUrl(url)
  }

  private fun probeBrowser() {
    val origin = localOrigin ?: return
    if (webView == null) {
      showWebViewError(if (systemMissing.isEmpty()) "系统 WebView 无法初始化" else systemMissing, null)
      return
    }
    browserStage = "systemProbe"
    mainHandler.removeCallbacks(browserTimeout)
    mainHandler.postDelayed(browserTimeout, 30000)
    loadBrowserUrl(origin.buildUpon().appendQueryParameter("probe", "1").build().toString())
  }

  private fun pageFinished(url: String?) {
    if (restarting || failed || isDestroyed || url == null || !isLocalOrigin(Uri.parse(url))) return
    val page = Uri.parse(url)
    if (browserStage == "page") {
      if (page.path != "/" || page.getQueryParameter("probe") != null || page.getQueryParameter("token") != null) return
      browserStage = "ready"
      mainHandler.removeCallbacks(browserTimeout)
      webView?.clearHistory()
      statusView.visibility = View.GONE
      progressView.visibility = View.GONE
      return
    }
    if (browserStage != "systemProbe" || page.getQueryParameter("probe") != "1" || page.getQueryParameter("token") != null) return
    webView?.evaluateJavascript("JSON.stringify(window.codaBrowserProbe)") { value ->
      if (restarting || failed || isDestroyed || browserStage != "systemProbe") return@evaluateJavascript
      try {
        val decoded = JSONTokener(value ?: "null").nextValue()
        if (decoded !is String) throw IOException("Missing browser probe result.")
        browserProbed(JSONObject(decoded))
      } catch (error: Exception) {
        systemMissing = "系统 WebView 无法完成能力检测"
        Log.w("CODAMobile", systemMissing, error)
        showWebViewError(systemMissing, error)
      }
    }
  }

  private fun browserProbed(result: JSONObject) {
    if (restarting || failed || isDestroyed || browserStage != "systemProbe") return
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
      systemMissing = names.toString()
      Log.w("CODAMobile", "System WebView missing: $systemMissing")
      showWebViewError("缺少能力：$systemMissing", null)
      return
    }
    browserStage = "page"
    Log.i("CODAMobile", "System WebView capability check passed: $userAgent")
    mainHandler.postDelayed(browserTimeout, 30000)
    loadBrowserUrl("http://127.0.0.1:${origin.port}/?mobile=1")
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
      webView?.evaluateJavascript(
        "window.dispatchEvent(new CustomEvent('coda:mobile-save',{detail:${JSONObject(detail as Map<*, *>)}}))",
        null,
      )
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

  // reinstall：本机服务自身启动失败时附带重装建议；系统 WebView 问题只提示更新内核。
  private fun showError(message: String, error: Exception?, reinstall: Boolean = true) {
    mainHandler.removeCallbacks(browserTimeout)
    mainHandler.post {
      if (isDestroyed || failed) return@post
      failed = true
      browserStage = "error"
      Log.e("CODAMobile", message, error)
      progressView.visibility = View.GONE
      val night = (resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
      applySystemBars(night)
      statusView.setBackgroundColor(if (night) Color.rgb(24, 24, 27) else Color.WHITE)
      statusView.setTextColor(if (night) Color.rgb(228, 228, 231) else Color.rgb(30, 41, 59))
      statusView.gravity = Gravity.TOP or Gravity.START
      val padding = (24 * resources.displayMetrics.density).toInt()
      statusView.setPadding(padding, padding * 2, padding, padding)
      statusView.setLineSpacing(0f, 1.25f)
      // 可选中文本自带滚动，长按即可复制日志反馈。
      statusView.setTextIsSelectable(true)
      statusView.text = errorText(message, reinstall, night)
      statusView.visibility = View.VISIBLE
    }
  }

  private fun errorText(message: String, reinstall: Boolean, night: Boolean): CharSequence {
    val summary = message.substringBefore("\n\n").trim()
    val detail = message.substringAfter("\n\n", "").trim()
    val muted = if (night) Color.rgb(161, 161, 170) else Color.rgb(100, 116, 139)
    val text = SpannableStringBuilder()
    fun append(value: String, vararg spans: Any) {
      val start = text.length
      text.append(value)
      for (span in spans) text.setSpan(span, start, text.length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
    }
    append("Coda Bot 无法启动", StyleSpan(Typeface.BOLD), RelativeSizeSpan(1.4f))
    append("\n\n$summary")
    if (reinstall) {
      append(
        "\n\n请完全退出后重新打开。多次失败时，建议从官网下载最新版覆盖安装（保留本机数据）；仍无法启动再卸载重装，卸载会清除手机本机的会话、账号登录与创作记录。",
        ForegroundColorSpan(muted),
        RelativeSizeSpan(0.9f),
      )
    }
    if (detail.isNotEmpty()) {
      append("\n\n错误日志（长按可复制）", StyleSpan(Typeface.BOLD), RelativeSizeSpan(0.85f), ForegroundColorSpan(muted))
      append("\n$detail", TypefaceSpan("monospace"), RelativeSizeSpan(0.75f), ForegroundColorSpan(muted))
    }
    return text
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
    // onResume 时系统可能仍判定应用在后台而拒绝启动服务，获得焦点后补启动。
    mobileService.ensureService(this)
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
    val view = webView
    if (!isLocalPage() || browserStage != "ready" || view == null) {
      finish()
      return
    }
    view.evaluateJavascript("Boolean(typeof window.codaHandleBack==='function'&&window.codaHandleBack())") { value ->
      if (value == "true") {
        performHaptic("back")
        return@evaluateJavascript
      }
      if (view.canGoBack()) {
        performHaptic("back")
        view.goBack()
      } else finish()
    }
  }

  // 走系统触感反馈，遵循“触摸反馈”开关，不需要 VIBRATE 权限。
  private fun performHaptic(kind: String) {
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
    finishMedia(false)
    mediaPermissionPending = false
    fileCallback?.onReceiveValue(null)
    fileCallback = null
    pendingSave?.let { finishSave(it, null, null) }
    pendingSave = null
    mobileService.detachActivity(bunListener, isFinishing && !isChangingConfigurations)
    mainHandler.removeCallbacksAndMessages(null)
    webView?.destroy()
    super.onDestroy()
  }
}
