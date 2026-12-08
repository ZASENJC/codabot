package com.coda.mobile

import android.Manifest
import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.net.Uri
import android.net.http.SslError
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.View
import android.webkit.ConsoleMessage
import android.webkit.CookieManager
import android.webkit.GeolocationPermissions
import android.webkit.JsPromptResult
import android.webkit.JsResult
import android.webkit.MimeTypeMap
import android.webkit.PermissionRequest
import android.webkit.RenderProcessGoneDetail
import android.webkit.SslErrorHandler
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Toast
import androidx.activity.OnBackPressedCallback
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import com.coda.mobile.tauri.mobilePlugin
import com.coda.mobile.tauri.mobileService
import java.io.IOException
import org.json.JSONObject
import org.json.JSONTokener

class MainActivity : TauriActivity() {
  private val mainHandler = Handler(Looper.getMainLooper())

  private var codaWebView: WebView? = null
  private var browserStage = "waiting"
  private var systemMissing = ""

  private var mediaRequest: PermissionRequest? = null
  private var mediaOrigin: Uri? = null
  private var mediaResources: Array<String>? = null
  private var mediaPermissions: Array<String>? = null
  private var mediaPermissionPending = false

  private var fileCallback: ValueCallback<Array<Uri>>? = null

  private lateinit var mediaPermissionLauncher: ActivityResultLauncher<Array<String>>
  private lateinit var fileChooserLauncher: ActivityResultLauncher<Intent>

  private val browserTimeout = Runnable {
    val suffix = if (systemMissing.isEmpty()) "" else "\n系统 WebView 缺少：$systemMissing"
    showErrorPage(
      "浏览器启动超时。请前往应用商店更新「Android System WebView」或 Chrome 浏览器后重新打开 Coda Bot。$suffix",
    )
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    com.coda.mobile.tauri.mobileVault.initRuntime(applicationContext)
    mediaPermissionLauncher = registerForActivityResult(
      ActivityResultContracts.RequestMultiplePermissions(),
    ) { grantResults ->
      mediaPermissionPending = false
      val allGranted = grantResults.isNotEmpty() && grantResults.values.all { it }
      finishMedia(allGranted)
    }
    fileChooserLauncher = registerForActivityResult(
      ActivityResultContracts.StartActivityForResult(),
    ) { result ->
      handleFileChooserResult(result.resultCode, result.data)
    }

    super.onCreate(savedInstanceState)

    onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
      override fun handleOnBackPressed() {
        handleBackNavigation()
      }
    })

    mobilePlugin.setHostStateObserver(this) { phase, _ ->
      mainHandler.post {
        when (phase) {
          "ready" -> {
            systemMissing = ""
            browserStage = "systemProbe"
            scheduleBrowserTimeout()
          }
          "restarting" -> {
            finishMedia(false)
            cancelFileChooser()
            mainHandler.removeCallbacks(browserTimeout)
            systemMissing = ""
            browserStage = "restarting"
          }
          "error" -> {
            finishMedia(false)
            cancelFileChooser()
            mainHandler.removeCallbacks(browserTimeout)
            browserStage = "error"
          }
        }
      }
    }
    mobileService.notifyActivityCreated(id)
  }

  override fun onWebViewCreate(webView: WebView) {
    super.onWebViewCreate(webView)
    codaWebView = webView
    mobileService.notifyActivityWebViewReady(id)
    webView.overScrollMode = View.OVER_SCROLL_NEVER
    webView.isVerticalScrollBarEnabled = false
    webView.isHorizontalScrollBarEnabled = false
    CookieManager.getInstance().apply {
      setAcceptCookie(true)
      setAcceptThirdPartyCookies(webView, true)
    }
    webView.settings.apply {
      allowFileAccess = false
      allowContentAccess = true
      useWideViewPort = true
      loadWithOverviewMode = true
      setSupportZoom(false)
      setSupportMultipleWindows(false)
    }

    // Wry 在 setWebView（触发 onWebViewCreate）返回后才同步调用 setWebViewClient(RustWebViewClient)、
    // setWebChromeClient(RustWebChromeClient)、setContentView 与 PluginManager.onWebViewCreated；
    // 切到主线程下一拍再包一层委托，并幂等绑定 mobilePlugin（同进程重建 Activity 时 Tauri 不会再调 load）。
    mainHandler.post {
      if (codaWebView !== webView || isDestroyed) return@post
      mobilePlugin.onActivityWebViewCreated(this, webView)
      val delegateClient = webView.webViewClient
      val delegateChrome = webView.webChromeClient
      if (delegateClient !is codaWebViewClient) {
        webView.webViewClient = codaWebViewClient(delegateClient)
      }
      if (delegateChrome !is codaWebChromeClient) {
        webView.webChromeClient = codaWebChromeClient(delegateChrome)
      }
      val currentUrl = webView.url
      if (currentUrl != null) {
        handlePageStarted(currentUrl)
        if (webView.progress == 100) {
          handlePageFinished(webView, currentUrl)
        }
      }
    }
  }

  override fun onWindowFocusChanged(hasFocus: Boolean) {
    super.onWindowFocusChanged(hasFocus)
    if (!hasFocus) return
    mobilePlugin.onWindowFocusGained(this)
  }

  override fun onDestroy() {
    mobilePlugin.clearHostStateObserver(this)
    mobileService.notifyActivityDestroyed(id, isChangingConfigurations)
    finishMedia(false)
    mediaPermissionPending = false
    cancelFileChooser()
    mainHandler.removeCallbacksAndMessages(null)
    codaWebView = null
    super.onDestroy()
  }

  private fun isLocalPage(): Boolean {
    if (isDestroyed || isFinishing) return false
    val rawUrl = codaWebView?.url ?: return false
    return mobilePlugin.isLocalOrigin(Uri.parse(rawUrl))
  }

  private fun scheduleBrowserTimeout() {
    mainHandler.removeCallbacks(browserTimeout)
    mainHandler.postDelayed(browserTimeout, 30_000L)
  }

  private fun showWebViewError(reason: String, error: Exception?) {
    if (error != null) Log.w("CODAMobile", reason, error)
    showErrorPage("请前往应用商店更新「Android System WebView」或 Chrome 浏览器后重新打开 Coda Bot。\n系统 WebView 不可用：$reason")
  }

  private fun showErrorPage(message: String) {
    mainHandler.removeCallbacks(browserTimeout)
    mainHandler.post {
      if (isDestroyed || isFinishing || browserStage == "error") return@post
      browserStage = "error"
      Log.e("CODAMobile", message)
      val errorUri = Uri.Builder()
        .scheme("http")
        .authority("tauri.localhost")
        .path("/index.html")
        .appendQueryParameter("error", message.trim().take(500))
        .build()
        .toString()
      codaWebView?.loadUrl(errorUri)
    }
  }

  private fun backgroundOrFinish() {
    if (!moveTaskToBack(true)) {
      finish()
    }
  }

  private fun handleBackNavigation() {
    val view = codaWebView
    if (!isLocalPage() || browserStage != "ready" || view == null) {
      backgroundOrFinish()
      return
    }
    view.evaluateJavascript("Boolean(typeof window.codaHandleBack==='function'&&window.codaHandleBack())") { value ->
      if (value == "true") {
        mobilePlugin.performHaptic("back")
        return@evaluateJavascript
      }
      if (view.canGoBack()) {
        mobilePlugin.performHaptic("back")
        view.goBack()
      } else {
        backgroundOrFinish()
      }
    }
  }

  private fun handlePageStarted(url: String?) {
    if (isDestroyed || isFinishing || url == null || browserStage == "error" || browserStage == "restarting") return
    val page = Uri.parse(url)
    if (!mobilePlugin.isLocalOrigin(page)) return
    if (page.getQueryParameter("probe") == "1" && browserStage != "systemProbe" && browserStage != "probing") {
      browserStage = "systemProbe"
      scheduleBrowserTimeout()
    }
  }

  private fun handlePageFinished(view: WebView, url: String?) {
    if (isDestroyed || isFinishing || url == null || browserStage == "error" || browserStage == "restarting") return
    val page = Uri.parse(url)
    if (!mobilePlugin.isLocalOrigin(page)) return

    if (browserStage == "page") {
      if (page.path != "/" || page.getQueryParameter("probe") != null || page.getQueryParameter("token") != null) return
      browserStage = "ready"
      mainHandler.removeCallbacks(browserTimeout)
      view.clearHistory()
      return
    }

    if (browserStage != "systemProbe" || page.getQueryParameter("probe") != "1" || page.getQueryParameter("token") != null) return
    browserStage = "probing"
    view.evaluateJavascript("JSON.stringify(window.codaBrowserProbe)") { value ->
      if (isDestroyed || isFinishing || browserStage != "probing") return@evaluateJavascript
      try {
        val decoded = JSONTokener(value ?: "null").nextValue()
        if (decoded !is String) throw IOException("Missing browser probe result.")
        browserProbed(view, JSONObject(decoded))
      } catch (error: Exception) {
        systemMissing = "系统 WebView 无法完成能力检测"
        showWebViewError(systemMissing, error)
      }
    }
  }

  private fun browserProbed(view: WebView, result: JSONObject) {
    if (isDestroyed || isFinishing || browserStage != "probing") return
    val origin = mobilePlugin.currentLocalOrigin() ?: throw IOException("Missing local origin.")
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
    scheduleBrowserTimeout()
    view.loadUrl("http://127.0.0.1:${origin.port}/?mobile=1")
  }

  private fun requestMedia(request: PermissionRequest) {
    val resources = request.resources
    val permissions = ArrayList<String>()
    if (resources != null) {
      for (resource in resources) {
        when (resource) {
          PermissionRequest.RESOURCE_VIDEO_CAPTURE -> permissions.add(Manifest.permission.CAMERA)
          PermissionRequest.RESOURCE_AUDIO_CAPTURE -> permissions.add(Manifest.permission.RECORD_AUDIO)
          else -> {
            request.deny()
            return
          }
        }
      }
    }
    if (
      resources == null ||
      permissions.isEmpty() ||
      !mobilePlugin.isLocalOrigin(request.origin) ||
      !isLocalPage() ||
      mediaRequest != null ||
      mediaPermissionPending
    ) {
      request.deny()
      return
    }
    val missing = permissions
      .filter { checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
      .distinct()
      .toTypedArray()
    if (missing.isEmpty()) {
      request.grant(resources)
      return
    }
    mediaRequest = request
    mediaOrigin = request.origin
    mediaResources = resources
    mediaPermissions = permissions.toTypedArray()
    mediaPermissionPending = true
    try {
      mediaPermissionLauncher.launch(missing)
    } catch (error: RuntimeException) {
      mediaPermissionPending = false
      finishMedia(false)
      Log.w("CODAMobile", "Unable to request media permission", error)
    }
  }

  private fun cancelMedia(request: PermissionRequest) {
    if (mediaRequest !== request) return
    mediaRequest = null
    mediaOrigin = null
    mediaResources = null
    mediaPermissions = null
  }

  private fun finishMedia(allowed: Boolean) {
    val request = mediaRequest
    val origin = mediaOrigin
    val resources = mediaResources
    val permissions = mediaPermissions
    mediaRequest = null
    mediaOrigin = null
    mediaResources = null
    mediaPermissions = null
    if (request == null) return
    var granted = allowed && mobilePlugin.isLocalOrigin(origin) && isLocalPage() && permissions != null && resources != null
    if (permissions != null) {
      for (permission in permissions) {
        if (checkSelfPermission(permission) != PackageManager.PERMISSION_GRANTED) granted = false
      }
    }
    try {
      if (granted && resources != null) request.grant(resources) else request.deny()
    } catch (error: IllegalStateException) {
      Log.w("CODAMobile", "PermissionRequest already settled", error)
    }
  }

  private fun openFileChooser(
    callback: ValueCallback<Array<Uri>>,
    params: WebChromeClient.FileChooserParams,
  ): Boolean {
    if (mobilePlugin.hasPendingSave()) {
      callback.onReceiveValue(null)
      return true
    }
    cancelFileChooser()
    val intent = try {
      buildFileChooserIntent(params)
    } catch (_: Exception) {
      callback.onReceiveValue(null)
      Toast.makeText(this, "Unable to open the file picker.", Toast.LENGTH_LONG).show()
      return true
    }
    fileCallback = callback
    mobilePlugin.setFileChooserActive(true)
    try {
      fileChooserLauncher.launch(intent)
    } catch (_: ActivityNotFoundException) {
      cancelFileChooser()
      Toast.makeText(this, "No system file picker is available.", Toast.LENGTH_LONG).show()
    } catch (_: Exception) {
      cancelFileChooser()
      Toast.makeText(this, "Unable to open the file picker.", Toast.LENGTH_LONG).show()
    }
    return true
  }

  private fun buildFileChooserIntent(params: WebChromeClient.FileChooserParams): Intent {
    val intent = params.createIntent()
    if (params.mode == WebChromeClient.FileChooserParams.MODE_OPEN_MULTIPLE) {
      intent.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
    }
    val rawAcceptTypes = params.acceptTypes?.filter { it.isNotBlank() }.orEmpty()
    val currentType = intent.type
    if (rawAcceptTypes.size > 1 || (currentType != null && currentType.startsWith("."))) {
      val resolvedTypes = resolveMimeTypes(rawAcceptTypes)
      if (resolvedTypes.isNotEmpty()) {
        intent.putExtra(Intent.EXTRA_MIME_TYPES, resolvedTypes)
        if (currentType == null || currentType.startsWith(".")) {
          intent.type = if (resolvedTypes.size == 1) resolvedTypes[0] else "*/*"
        }
      } else if (currentType == null || currentType.startsWith(".")) {
        intent.type = "*/*"
      }
    }
    return intent
  }

  private fun resolveMimeTypes(acceptTypes: List<String>): Array<String> {
    val mimeMap = MimeTypeMap.getSingleton()
    val result = LinkedHashSet<String>()
    for (entry in acceptTypes) {
      val trimmed = entry.trim()
      if (trimmed.isEmpty()) continue
      if (trimmed.startsWith(".")) {
        val ext = trimmed.substring(1).lowercase()
        val mime = mimeMap.getMimeTypeFromExtension(ext)
        if (!mime.isNullOrEmpty()) result.add(mime)
      } else {
        result.add(trimmed)
      }
    }
    return result.toTypedArray()
  }

  private fun handleFileChooserResult(resultCode: Int, data: Intent?) {
    val currentCallback = fileCallback ?: return
    fileCallback = null
    mobilePlugin.setFileChooserActive(false)
    var files: Array<Uri>? = null
    if (resultCode == Activity.RESULT_OK && data != null) {
      val clipData = data.clipData
      val dataUri = data.data
      if (clipData != null) {
        val uris = ArrayList<Uri>(clipData.itemCount)
        for (index in 0 until clipData.itemCount) {
          val uri = clipData.getItemAt(index)?.uri
          if (uri != null) uris.add(uri)
        }
        if (uris.isNotEmpty()) files = uris.toTypedArray()
      } else if (dataUri != null) {
        files = arrayOf(dataUri)
      }
    }
    if (files != null && files.any { it.scheme != "content" }) {
      files = null
      Toast.makeText(this, "请选择系统文件选择器提供的文件", Toast.LENGTH_LONG).show()
    }
    currentCallback.onReceiveValue(files)
  }

  private fun cancelFileChooser() {
    val pending = fileCallback
    fileCallback = null
    mobilePlugin.setFileChooserActive(false)
    pending?.onReceiveValue(null)
  }

  private inner class codaWebViewClient(
    private val delegate: WebViewClient?,
  ) : WebViewClient() {
    override fun shouldInterceptRequest(
      view: WebView,
      request: WebResourceRequest,
    ): WebResourceResponse? {
      return delegate?.shouldInterceptRequest(view, request)
    }

    override fun shouldOverrideUrlLoading(
      view: WebView,
      request: WebResourceRequest,
    ): Boolean {
      return delegate?.shouldOverrideUrlLoading(view, request) ?: false
    }

    override fun onPageStarted(view: WebView, url: String?, favicon: Bitmap?) {
      delegate?.onPageStarted(view, url, favicon)
      handlePageStarted(url)
    }

    override fun onPageFinished(view: WebView, url: String?) {
      delegate?.onPageFinished(view, url)
      handlePageFinished(view, url)
    }

    override fun doUpdateVisitedHistory(view: WebView, url: String?, isReload: Boolean) {
      if (delegate != null) delegate.doUpdateVisitedHistory(view, url, isReload)
      else super.doUpdateVisitedHistory(view, url, isReload)
    }

    override fun onReceivedError(
      view: WebView,
      request: WebResourceRequest,
      error: WebResourceError,
    ) {
      if (request.isForMainFrame && mobilePlugin.isLocalOrigin(request.url)) {
        showErrorPage("Local page failed to load: ${error.description}")
        return
      }
      if (delegate != null) delegate.onReceivedError(view, request, error)
      else super.onReceivedError(view, request, error)
    }

    override fun onReceivedHttpError(
      view: WebView,
      request: WebResourceRequest,
      errorResponse: WebResourceResponse,
    ) {
      if (request.isForMainFrame && mobilePlugin.isLocalOrigin(request.url)) {
        showErrorPage("Local page returned HTTP ${errorResponse.statusCode}.")
        return
      }
      if (delegate != null) delegate.onReceivedHttpError(view, request, errorResponse)
      else super.onReceivedHttpError(view, request, errorResponse)
    }

    override fun onReceivedSslError(
      view: WebView?,
      handler: SslErrorHandler?,
      error: SslError?,
    ) {
      if (delegate != null) delegate.onReceivedSslError(view, handler, error)
      else super.onReceivedSslError(view, handler, error)
    }

    override fun onRenderProcessGone(
      view: WebView?,
      detail: RenderProcessGoneDetail?,
    ): Boolean {
      return delegate?.onRenderProcessGone(view, detail) ?: super.onRenderProcessGone(view, detail)
    }
  }

  private inner class codaWebChromeClient(
    private val delegate: WebChromeClient?,
  ) : WebChromeClient() {
    override fun onPermissionRequest(request: PermissionRequest) {
      mainHandler.post { requestMedia(request) }
    }

    override fun onPermissionRequestCanceled(request: PermissionRequest) {
      mainHandler.post { cancelMedia(request) }
    }

    override fun onShowFileChooser(
      webView: WebView,
      filePathCallback: ValueCallback<Array<Uri>>,
      fileChooserParams: FileChooserParams,
    ): Boolean {
      return openFileChooser(filePathCallback, fileChooserParams)
    }

    override fun onShowCustomView(view: View?, callback: CustomViewCallback?) {
      if (delegate != null) delegate.onShowCustomView(view, callback)
      else super.onShowCustomView(view, callback)
    }

    override fun onHideCustomView() {
      if (delegate != null) delegate.onHideCustomView()
      else super.onHideCustomView()
    }

    override fun getDefaultVideoPoster(): Bitmap? {
      return delegate?.defaultVideoPoster ?: super.getDefaultVideoPoster()
    }

    override fun onJsAlert(
      view: WebView?,
      url: String?,
      message: String?,
      result: JsResult?,
    ): Boolean {
      return delegate?.onJsAlert(view, url, message, result) ?: super.onJsAlert(view, url, message, result)
    }

    override fun onJsConfirm(
      view: WebView?,
      url: String?,
      message: String?,
      result: JsResult?,
    ): Boolean {
      return delegate?.onJsConfirm(view, url, message, result) ?: super.onJsConfirm(view, url, message, result)
    }

    override fun onJsPrompt(
      view: WebView?,
      url: String?,
      message: String?,
      defaultValue: String?,
      result: JsPromptResult?,
    ): Boolean {
      return delegate?.onJsPrompt(view, url, message, defaultValue, result)
        ?: super.onJsPrompt(view, url, message, defaultValue, result)
    }

    override fun onGeolocationPermissionsShowPrompt(
      origin: String?,
      callback: GeolocationPermissions.Callback?,
    ) {
      if (delegate != null) delegate.onGeolocationPermissionsShowPrompt(origin, callback)
      else super.onGeolocationPermissionsShowPrompt(origin, callback)
    }

    override fun onConsoleMessage(consoleMessage: ConsoleMessage?): Boolean {
      return delegate?.onConsoleMessage(consoleMessage) ?: super.onConsoleMessage(consoleMessage)
    }

    override fun onReceivedTitle(view: WebView?, title: String?) {
      if (delegate != null) delegate.onReceivedTitle(view, title)
      else super.onReceivedTitle(view, title)
    }

    override fun onProgressChanged(view: WebView?, newProgress: Int) {
      if (delegate != null) delegate.onProgressChanged(view, newProgress)
      else super.onProgressChanged(view, newProgress)
    }
  }
}
