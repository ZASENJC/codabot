package com.coda.mobile.tauri

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.SystemClock
import android.provider.Settings
import android.util.Log
import java.io.File
import java.io.IOException

internal data class serviceSnapshot(
  val phase: String,
  val origin: String?,
  val activeCount: Int,
  val error: String?,
)

class mobileService : Service() {
  internal interface listener {
    fun onHostReady(origin: Uri)
    fun onHostError(message: String, error: Exception?)
    fun onActivityCountChanged(count: Int)
  }

  companion object {
    private const val channelId = "background"
    private const val notificationId = 1
    private val mainHandler = Handler(Looper.getMainLooper())
    private val processLock = Any()

    @Volatile private var serviceInstance: mobileService? = null
    private var appContext: Context? = null
    private var currentListener: listener? = null
    private var activityAttached = false
    private var activityResumed = false
    private var lifecycleRevision = 0L
    private var runId = 0L
    private var activeRunId: Long? = null
    private var starting = false
    private var restarting = false
    private var localOrigin: Uri? = null
    private var activityCount = 0
    private var lastError: String? = null

    private val startupTimeout = Runnable {
      val message = "本地服务启动超时（60 秒）。请通过 Logcat 查看 CODAMobile 日志。"
      val targetStopId: Long?
      synchronized(processLock) {
        if (lastError != null || localOrigin != null || activeRunId == null) {
          targetStopId = null
        } else {
          targetStopId = stopHostStateLocked()
          lastError = message
        }
      }
      if (targetStopId != null) {
        Thread({ nativeStopHost(targetStopId) }, "mobileHostStop").start()
        handleFatalError(message, null)
      }
    }

    @JvmStatic
    external fun nativeStartHost(
      runId: Long,
      dataDir: String,
      botHome: String,
      exportDir: String,
      webRoot: String,
      deviceName: String,
      deviceUniqueId: String?,
      appVersion: String,
    )

    @JvmStatic
    external fun nativeStopHost(runId: Long)

    @JvmStatic
    external fun nativeSetLifecycle(revision: Long, attached: Boolean)

    @JvmStatic
    private external fun nativeOnActivityCreated(activityId: Int)

    @JvmStatic
    private external fun nativeOnActivityWebViewReady(activityId: Int)

    @JvmStatic
    private external fun nativeOnActivityDestroyed(activityId: Int, changingConfigurations: Boolean)

    fun notifyActivityCreated(activityId: Int) {
      nativeOnActivityCreated(activityId)
    }

    fun notifyActivityWebViewReady(activityId: Int) {
      nativeOnActivityWebViewReady(activityId)
    }

    fun notifyActivityDestroyed(activityId: Int, changingConfigurations: Boolean) {
      nativeOnActivityDestroyed(activityId, changingConfigurations)
    }

    @JvmStatic
    fun onHostReady(targetRunId: Long, rawUrl: String) {
      val url = Uri.parse(rawUrl)
      if (!isValidBootstrapUrl(url)) {
        onHostError(targetRunId, "本地服务返回了无效的回环地址")
        return
      }
      val listener = synchronized(processLock) {
        if (targetRunId != runId || activeRunId != targetRunId || localOrigin != null || restarting) {
          return
        }
        localOrigin = url
        mainHandler.removeCallbacks(startupTimeout)
        Log.i("CODAMobile", "Rust host ready on port ${url.port}")
        if (lastError == null) currentListener else null
      }
      mainHandler.post {
        val active = synchronized(processLock) {
          if (targetRunId == runId && lastError == null && localOrigin == url) currentListener else null
        } ?: listener
        active?.onHostReady(url)
      }
    }

    @JvmStatic
    fun onHostError(targetRunId: Long, message: String) {
      failRun(targetRunId, message, null)
    }

    @Suppress("PLATFORM_CLASS_MAPPED_TO_KOTLIN")
    private fun waitProcessLock(timeoutMs: Long) {
      (processLock as Object).wait(timeoutMs)
    }

    @Suppress("PLATFORM_CLASS_MAPPED_TO_KOTLIN")
    private fun notifyProcessLock() {
      (processLock as Object).notifyAll()
    }

    @JvmStatic
    fun prepareForeground(targetRunId: Long): Boolean {
      val listenerToNotify: listener?
      val countToNotify: Int
      val ready: Boolean
      synchronized(processLock) {
        if (targetRunId != runId || activeRunId != targetRunId || restarting) return false
        if (
          serviceInstance == null &&
          activityAttached &&
          activityResumed &&
          Looper.myLooper() != Looper.getMainLooper()
        ) {
          val contextToStart = appContext
          if (contextToStart != null) {
            mainHandler.post { ensureService(contextToStart) }
          }
          val deadline = SystemClock.uptimeMillis() + 1500L
          while (
            serviceInstance == null &&
            activityAttached &&
            activityResumed &&
            !restarting &&
            targetRunId == runId &&
            activeRunId == targetRunId
          ) {
            val remaining = deadline - SystemClock.uptimeMillis()
            if (remaining <= 0L) break
            try {
              waitProcessLock(remaining)
            } catch (_: InterruptedException) {
              Thread.currentThread().interrupt()
              break
            }
          }
        }
        val service = serviceInstance
        // 已在前台的任务可以继续；没有前台资格时明确拒绝新任务，不能先调用模型再尝试保活。
        ready = activityAttached && service != null &&
          (service.isForeground || (activityResumed && service.startForegroundNow()))
        listenerToNotify = if (ready) currentListener else null
        countToNotify = maxOf(activityCount, 1)
      }
      if (listenerToNotify != null) {
        mainHandler.post { listenerToNotify.onActivityCountChanged(countToNotify) }
      }
      return ready
    }

    @JvmStatic
    fun reportActivityCount(targetRunId: Long, count: Int, revision: Long, acceptingWork: Boolean) {
      val listener: listener?
      val service: mobileService?
      val shouldConfirmIdle: Boolean
      synchronized(processLock) {
        if (targetRunId != runId || activeRunId != targetRunId) return
        activityCount = count
        service = serviceInstance
        listener = currentListener
        shouldConfirmIdle = !acceptingWork && revision == lifecycleRevision && count == 0 && !restarting && !activityAttached
      }
      // 计数只更新通知；是否可退出只接受关闭任务入口后的带版本空闲确认。
      if (count == 0) service?.stopForegroundNow()
      if (count == 0 || service?.isForeground == true) {
        mainHandler.post { listener?.onActivityCountChanged(count) }
      }
      if (shouldConfirmIdle) {
        confirmIdle(targetRunId, revision)
      }
    }

    internal fun snapshot(): serviceSnapshot {
      return synchronized(processLock) {
        when {
          restarting -> serviceSnapshot("restarting", null, 0, null)
          lastError != null -> serviceSnapshot("error", null, 0, lastError)
          localOrigin != null -> serviceSnapshot("ready", localOrigin.toString(), activityCount, null)
          else -> serviceSnapshot("starting", null, activityCount, null)
        }
      }
    }

    internal fun isInErrorState(): Boolean {
      return synchronized(processLock) { lastError != null }
    }

    internal fun attachActivity(context: Context, listener: listener) {
      val resolvedApp = context.applicationContext
      mobileVault.initRuntime(resolvedApp)
      val origin: Uri?
      val error: String?
      val count: Int
      val rev: Long
      synchronized(processLock) {
        appContext = resolvedApp
        activityAttached = true
        lifecycleRevision++
        rev = lifecycleRevision
        currentListener = listener
        origin = localOrigin
        error = lastError
        count = activityCount
        if (origin == null && error == null && !starting && !restarting && activeRunId == null) {
          startHostLocked(resolvedApp)
        }
      }
      nativeSetLifecycle(rev, true)
      if (error != null) {
        listener.onHostError(error, null)
      } else if (origin != null) {
        listener.onHostReady(origin)
        if (count > 0) listener.onActivityCountChanged(count)
      }
    }

    internal fun resumeActivity(context: Context) {
      synchronized(processLock) {
        appContext = context.applicationContext
        activityResumed = true
      }
      ensureService(context)
    }

    // 必须在 Activity 已回到前台时启动普通 Service；锁屏亮起或刚从其他应用切回时系统可能仍判定为后台并拒绝启动，
    // 这时不能让 Activity 崩溃（会连带杀掉宿主与进行中的任务），等窗口获得焦点后再补启动。
    internal fun ensureService(context: Context) {
      try {
        context.startService(Intent(context, mobileService::class.java))
      } catch (error: IllegalStateException) {
        Log.w("CODAMobile", "应用尚未回到前台，等窗口获得焦点后再启动服务", error)
      }
    }

    internal fun pauseActivity() {
      synchronized(processLock) {
        activityResumed = false
        notifyProcessLock()
      }
    }

    internal fun detachActivity(listener: listener, finishingForReal: Boolean) {
      var revToPush: Long? = null
      synchronized(processLock) {
        if (currentListener !== listener) return
        currentListener = null
        if (finishingForReal) {
          activityAttached = false
          activityResumed = false
          lifecycleRevision++
          revToPush = lifecycleRevision
          notifyProcessLock()
        }
      }
      val rev = revToPush
      if (rev != null) {
        nativeSetLifecycle(rev, false)
      }
      stopServiceWithoutHost()
    }

    private fun confirmIdle(myRunId: Long, revision: Long) {
      val stopId: Long?
      synchronized(processLock) {
        if (myRunId != runId || revision != lifecycleRevision || activityAttached || restarting || activeRunId != myRunId) {
          return
        }
        stopId = stopHostStateLocked()
        lastError = null
      }
      if (stopId != null) {
        Thread({
          nativeStopHost(stopId)
          mainHandler.post { stopServiceWithoutHost() }
        }, "mobileIdleStop").start()
      } else {
        mainHandler.post { stopServiceWithoutHost() }
      }
    }

    private fun stopServiceWithoutHost() {
      val empty = synchronized(processLock) {
        !activityAttached && activeRunId == null && !starting && !restarting
      }
      if (!empty) return
      serviceInstance?.stopForegroundNow()
      serviceInstance?.stopSelf()
    }

    internal fun restartHost(
      context: Context,
      onRestarted: () -> Unit,
      onError: (String, Exception?) -> Unit,
    ) {
      val appContext = context.applicationContext
      val previousRunId: Long?
      val myRunId: Long
      synchronized(processLock) {
        if (restarting) {
          mainHandler.post { onError("正在重启本地服务，请稍候", null) }
          return
        }
        restarting = true
        previousRunId = stopHostStateLocked()
        lastError = null
        myRunId = runId
      }
      serviceInstance?.stopForegroundNow()
      Thread({
        try {
          if (previousRunId != null) {
            nativeStopHost(previousRunId)
          }
          var shouldStopService = false
          synchronized(processLock) {
            restarting = false
            if (myRunId != runId) return@Thread
            if (activityAttached) {
              startHostLocked(appContext)
            } else {
              shouldStopService = true
            }
          }
          if (shouldStopService) {
            mainHandler.post {
              serviceInstance?.stopForegroundNow()
              serviceInstance?.stopSelf()
            }
            return@Thread
          }
          mainHandler.post(onRestarted)
        } catch (error: Exception) {
          failRestart(myRunId, "Unable to restart Coda Bot: ${error.message}", error, onError)
        }
      }, "mobileRestart").start()
    }

    private fun failRestart(
      myRunId: Long,
      message: String,
      error: Exception,
      onError: (String, Exception?) -> Unit,
    ) {
      val stopId: Long?
      val shouldReport: Boolean
      synchronized(processLock) {
        restarting = false
        if (myRunId != runId) {
          stopId = null
          shouldReport = false
        } else {
          stopId = stopHostStateLocked()
          lastError = message
          shouldReport = true
        }
      }
      if (stopId != null) {
        Thread({ nativeStopHost(stopId) }, "mobileHostStop").start()
      }
      if (!shouldReport) return
      mainHandler.post {
        onError(message, error)
        handleFatalError(message, error)
      }
    }

    private fun startHostLocked(appContext: Context) {
      runId++
      val myRunId = runId
      activeRunId = myRunId
      starting = true
      localOrigin = null
      lastError = null
      activityCount = 0
      Thread({ runHost(appContext, myRunId) }, "mobileHost").start()
    }

    private fun isRunCanceled(myRunId: Long): Boolean {
      return synchronized(processLock) { myRunId != runId }
    }

    private fun isValidBootstrapUrl(url: Uri): Boolean {
      if (
        url.scheme != "http" ||
        url.host != "127.0.0.1" ||
        url.userInfo != null ||
        url.port < 1 ||
        url.port > 65535 ||
        url.path != "/" ||
        url.fragment != null
      ) {
        return false
      }
      val names = url.queryParameterNames
      if (names.size != 1 || !names.contains("token")) return false
      val tokens = url.getQueryParameters("token")
      if (tokens.size != 1) return false
      val token = tokens[0]
      return token.isNotEmpty() && token.length <= 256 && token.all { it.code in 0x21..0x7e }
    }

    @Suppress("DEPRECATION")
    private fun resolveAppVersion(appContext: Context): String {
      return runCatching {
        val info = if (Build.VERSION.SDK_INT >= 33) {
          appContext.packageManager.getPackageInfo(
            appContext.packageName,
            PackageManager.PackageInfoFlags.of(0),
          )
        } else {
          appContext.packageManager.getPackageInfo(appContext.packageName, 0)
        }
        info.versionName?.trim()?.takeIf { it.isNotEmpty() }
      }.getOrNull() ?: "0.1.0"
    }

    private fun runHost(appContext: Context, myRunId: Long) {
      try {
        mobileVault.initRuntime(appContext)
        val appDirectory = mobilePayload.prepareLocked(appContext) { isRunCanceled(myRunId) } ?: return
        val dataDir = File(appContext.filesDir, "data").absolutePath
        val botHome = File(appContext.filesDir, ".coda").absolutePath
        val exportDir = File(appContext.cacheDir, "codaExports").absolutePath
        val webRoot = File(appDirectory, "web").absolutePath
        val deviceName = "${Build.MANUFACTURER} ${Build.MODEL}".trim()
        val androidId = runCatching {
          Settings.Secure.getString(appContext.contentResolver, Settings.Secure.ANDROID_ID)
        }.getOrNull()?.trim()
        val deviceUniqueId = if (!androidId.isNullOrEmpty() && androidId != "9774d56d682e549c") {
          "android:$androidId"
        } else {
          null
        }
        val appVersion = resolveAppVersion(appContext)
        val rev: Long
        val attached: Boolean
        synchronized(processLock) {
          if (myRunId != runId) return
          starting = false
          rev = lifecycleRevision
          attached = activityAttached
          mainHandler.removeCallbacks(startupTimeout)
          mainHandler.postDelayed(startupTimeout, 60000)
        }
        nativeSetLifecycle(rev, attached)
        nativeStartHost(
          myRunId,
          dataDir,
          botHome,
          exportDir,
          webRoot,
          deviceName,
          deviceUniqueId,
          appVersion,
        )
      } catch (error: Exception) {
        failRun(myRunId, "无法启动本地服务：${error.message}", error)
      }
    }

    private fun failRun(myRunId: Long, message: String, error: Exception?) {
      val stopId: Long?
      val shouldHandle: Boolean
      synchronized(processLock) {
        if (myRunId != runId || lastError != null) {
          stopId = null
          shouldHandle = false
        } else {
          stopId = stopHostStateLocked()
          lastError = message
          shouldHandle = true
        }
      }
      if (stopId != null) {
        Thread({ nativeStopHost(stopId) }, "mobileHostStop").start()
      }
      if (!shouldHandle) return
      mainHandler.post { handleFatalError(message, error) }
    }

    private fun handleFatalError(message: String, error: Exception?) {
      Log.e("CODAMobile", message, error)
      serviceInstance?.stopForegroundNow()
      val listener: listener?
      val attached: Boolean
      synchronized(processLock) {
        listener = currentListener
        attached = activityAttached
      }
      listener?.onHostError(message, error)
      if (!attached) {
        serviceInstance?.stopSelf()
      }
    }

    private fun stopHostStateLocked(): Long? {
      runId++
      starting = false
      localOrigin = null
      activityCount = 0
      mainHandler.removeCallbacks(startupTimeout)
      val prev = activeRunId
      activeRunId = null
      notifyProcessLock()
      return prev
    }
  }

  @Volatile private var isForeground = false

  override fun onCreate() {
    super.onCreate()
    mobileVault.initRuntime(applicationContext)
    synchronized(processLock) {
      serviceInstance = this
      notifyProcessLock()
    }
    syncServiceState()
  }

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    synchronized(processLock) {
      serviceInstance = this
      notifyProcessLock()
    }
    syncServiceState()
    return START_NOT_STICKY
  }

  override fun onBind(intent: Intent?): IBinder? = null

  override fun onTaskRemoved(rootIntent: Intent?) {
    super.onTaskRemoved(rootIntent)
    var revToPush: Long? = null
    synchronized(processLock) {
      // 快速重开后旧任务的移除回调可能才送达，不关闭已经恢复前台的 Activity。
      if (activityResumed) return
      activityAttached = false
      activityResumed = false
      currentListener = null
      lifecycleRevision++
      revToPush = lifecycleRevision
      notifyProcessLock()
    }
    val rev = revToPush
    if (rev != null) {
      nativeSetLifecycle(rev, false)
    }
    stopServiceWithoutHost()
  }

  override fun onDestroy() {
    synchronized(processLock) {
      if (serviceInstance === this) {
        serviceInstance = null
      }
      notifyProcessLock()
    }
    isForeground = false
    // 系统停止普通 Service 不代表宿主空闲；返回 Activity 后在 onResume 重建服务。
    super.onDestroy()
  }

  private fun syncServiceState() {
    var count = 0
    var shouldStop = false
    var revToPush: Long? = null
    synchronized(processLock) {
      if (activityAttached && localOrigin == null && lastError == null && !starting && !restarting && activeRunId == null) {
        startHostLocked(applicationContext)
        revToPush = lifecycleRevision
      }
      count = activityCount
      if (!activityAttached && count == 0 && !starting && !restarting && activeRunId == null) {
        shouldStop = true
      }
    }
    val rev = revToPush
    if (rev != null) {
      nativeSetLifecycle(rev, true)
    }
    if (count > 0 && activityResumed) {
      startForegroundNow()
    } else if (shouldStop) {
      stopForegroundNow()
      stopSelf()
    }
  }

  private fun startForegroundNow(): Boolean {
    if (isForeground) return true
    try {
      val manager = getSystemService(NotificationManager::class.java)
      manager?.createNotificationChannel(
        NotificationChannel(channelId, "后台任务", NotificationManager.IMPORTANCE_LOW),
      )
      val launchIntent = packageManager.getLaunchIntentForPackage(packageName)?.apply {
        addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
      } ?: Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER).setPackage(packageName)
      val pendingIntent = PendingIntent.getActivity(
        this,
        0,
        launchIntent,
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
      )
      // 通知小图标须为单色位图，由应用打包带入 ic_stat_coda；纯库编译回退应用图标。
      val smallIcon = resources.getIdentifier("ic_stat_coda", "drawable", packageName)
        .takeIf { it != 0 } ?: applicationInfo.icon
      val notification = Notification.Builder(this, channelId)
        .setSmallIcon(smallIcon)
        .setContentTitle("Coda 正在后台生成")
        .setContentText("完成后回到应用查看结果")
        .setContentIntent(pendingIntent)
        .setOngoing(true)
        .build()
      if (Build.VERSION.SDK_INT >= 29) {
        startForeground(notificationId, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
      } else {
        startForeground(notificationId, notification)
      }
      isForeground = true
      return true
    } catch (error: RuntimeException) {
      // 包含 API 31+ 的 ForegroundServiceStartNotAllowedException 与权限拒绝，握手必须明确失败。
      Log.e("CODAMobile", "无法启动前台服务通知，拒绝新任务", error)
      return false
    }
  }

  private fun stopForegroundNow() {
    try {
      stopForeground(STOP_FOREGROUND_REMOVE)
      isForeground = false
    } catch (error: RuntimeException) {
      Log.w("CODAMobile", "停止前台服务通知失败", error)
    }
  }
}
