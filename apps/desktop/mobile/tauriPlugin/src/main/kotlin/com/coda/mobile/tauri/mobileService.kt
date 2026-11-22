package com.coda.mobile.tauri

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.provider.Settings
import android.util.Log
import java.io.BufferedReader
import java.io.File
import java.io.IOException
import java.io.InputStreamReader
import java.nio.charset.StandardCharsets
import java.util.concurrent.TimeUnit
import org.json.JSONObject

internal data class serviceSnapshot(
  val phase: String,
  val origin: String?,
  val activeCount: Int,
  val error: String?,
)

class mobileService : Service() {
  internal interface listener {
    fun onBunReady(origin: Uri)
    fun onBunError(message: String, error: Exception?)
    fun onActivityCountChanged(count: Int)
  }

  companion object {
    private const val channelId = "background"
    private const val notificationId = 1
    private const val activityPrefix = "CODA_MOBILE_ACTIVITY="
    private const val preparePrefix = "CODA_MOBILE_PREPARE="
    private const val idlePrefix = "CODA_MOBILE_IDLE="
    private const val urlPrefix = "CODA_MOBILE_URL="
    private val sourceLineRegex = Regex("^\\s*\\d+\\s*\\|.*")
    private val mainHandler = Handler(Looper.getMainLooper())
    private val processLock = Any()

    private var serviceInstance: mobileService? = null
    private var currentListener: listener? = null
    private var activityAttached = false
    private var activityResumed = false
    private var lifecycleRevision = 0L
    private var runId = 0L
    private var starting = false
    private var restarting = false
    private var bunProcess: Process? = null
    private var localOrigin: Uri? = null
    private var activityCount = 0
    private var lastError: String? = null

    private val startupTimeout = Runnable {
      val message = "Bun 启动超时（60 秒）。请通过 Logcat 查看 CODAMobile 日志。"
      val timedOut = synchronized(processLock) {
        val process = bunProcess
        if (lastError != null || localOrigin != null || process == null || !process.isAlive) {
          false
        } else {
          stopBunLocked()
          lastError = message
          true
        }
      }
      if (timedOut) handleFatalError(message, null)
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
      val appContext = context.applicationContext
      val origin: Uri?
      val error: String?
      val count: Int
      synchronized(processLock) {
        activityAttached = true
        lifecycleRevision++
        sendLifecycleLocked()
        currentListener = listener
        origin = localOrigin
        error = lastError
        count = activityCount
        if (origin == null && error == null && !starting && !restarting && bunProcess == null) {
          startBunLocked(appContext)
        }
      }
      if (error != null) {
        listener.onBunError(error, null)
      } else if (origin != null) {
        listener.onBunReady(origin)
        if (count > 0) listener.onActivityCountChanged(count)
      }
    }

    internal fun resumeActivity(context: Context) {
      synchronized(processLock) { activityResumed = true }
      ensureService(context)
    }

    // 必须在 Activity 已回到前台时启动普通 Service；锁屏亮起或刚从其他应用切回时系统可能仍判定为后台并拒绝启动，
    // 这时不能让 Activity 崩溃（会连带杀掉 Bun 与进行中的任务），等窗口获得焦点后再补启动。
    internal fun ensureService(context: Context) {
      try {
        context.startService(Intent(context, mobileService::class.java))
      } catch (error: IllegalStateException) {
        Log.w("CODAMobile", "应用尚未回到前台，等窗口获得焦点后再启动服务", error)
      }
    }

    internal fun pauseActivity() {
      synchronized(processLock) { activityResumed = false }
    }

    internal fun detachActivity(listener: listener, finishingForReal: Boolean) {
      synchronized(processLock) {
        if (currentListener !== listener) return
        currentListener = null
        if (finishingForReal) {
          activityAttached = false
          activityResumed = false
          lifecycleRevision++
          sendLifecycleLocked()
        }
      }
      stopServiceWithoutProcess()
    }

    private fun sendControlLocked(control: JSONObject) {
      val process = bunProcess ?: return
      try {
        process.outputStream.write((control.toString() + "\n").toByteArray(StandardCharsets.UTF_8))
        process.outputStream.flush()
      } catch (error: IOException) {
        // 失联不能视作空闲；保留 Bun，由退出检测或下一次前台恢复处理。
        Log.e("CODAMobile", "无法发送 Bun 生命周期消息，保留正在运行的进程", error)
      }
    }

    private fun sendLifecycleLocked() {
      sendControlLocked(JSONObject().put("type", "lifecycle").put("revision", lifecycleRevision).put("attached", activityAttached))
    }

    private fun prepareActivity(myRunId: Long, id: Long) {
      synchronized(processLock) {
        if (myRunId != runId) return
        val service = serviceInstance
        // 已在前台的任务可以继续；没有前台资格时明确拒绝新任务，不能先调用模型再尝试保活。
        val ready = activityAttached && service != null &&
          (service.isForeground || (activityResumed && service.startForegroundNow()))
        sendControlLocked(JSONObject().put("type", "prepared").put("id", id).put("ready", ready))
        if (ready) currentListener?.onActivityCountChanged(activityCount)
      }
    }

    private fun confirmIdle(myRunId: Long, revision: Long) {
      synchronized(processLock) {
        if (myRunId != runId || revision != lifecycleRevision || activityAttached || restarting) return
        stopBunLocked()
        lastError = null
      }
      serviceInstance?.stopForegroundNow()
      serviceInstance?.stopSelf()
    }

    private fun stopServiceWithoutProcess() {
      val empty = synchronized(processLock) { !activityAttached && bunProcess == null && !starting && !restarting }
      if (!empty) return
      serviceInstance?.stopForegroundNow()
      serviceInstance?.stopSelf()
    }

    internal fun restartBun(
      context: Context,
      onRestarted: () -> Unit,
      onError: (String, Exception?) -> Unit,
    ) {
      val appContext = context.applicationContext
      val previousProcess: Process?
      val myRunId: Long
      synchronized(processLock) {
        if (restarting) {
          mainHandler.post { onError("正在重启本地服务，请稍候", null) }
          return
        }
        restarting = true
        previousProcess = bunProcess
        stopBunLocked()
        lastError = null
        myRunId = runId
      }
      serviceInstance?.stopForegroundNow()
      Thread({
        try {
          if (previousProcess != null && !previousProcess.waitFor(5, TimeUnit.SECONDS)) {
            throw IOException("The previous Bun service did not stop.")
          }
          var shouldStopService = false
          synchronized(processLock) {
            restarting = false
            if (myRunId != runId) return@Thread
            if (activityAttached) {
              startBunLocked(appContext)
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
        } catch (error: InterruptedException) {
          Thread.currentThread().interrupt()
          failRestart(myRunId, "Unable to restart Coda Bot: interrupted while stopping Bun.", error, onError)
        } catch (error: IOException) {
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
      val shouldReport = synchronized(processLock) {
        restarting = false
        if (myRunId != runId) {
          false
        } else {
          stopBunLocked()
          lastError = message
          true
        }
      }
      if (!shouldReport) return
      mainHandler.post {
        onError(message, error)
        handleFatalError(message, error)
      }
    }

    private fun startBunLocked(appContext: Context) {
      runId++
      val myRunId = runId
      starting = true
      localOrigin = null
      lastError = null
      activityCount = 0
      Thread({ runBun(appContext, myRunId) }, "mobileBun").start()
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

    private fun runBun(appContext: Context, myRunId: Long) {
      try {
        val appDirectory = mobilePayload.prepareLocked(appContext) { isRunCanceled(myRunId) } ?: return
        val nativeDirectory = appContext.applicationInfo.nativeLibraryDir
        val runtime = File(nativeDirectory, "libbun.so")
        if (!runtime.canExecute()) throw IOException("APK 中缺少可执行 Bun：$runtime")
        val builder = ProcessBuilder(runtime.absolutePath, "--no-orphans", File(appDirectory, "server.js").absolutePath)
        builder.directory(appDirectory).redirectErrorStream(true)
        val env = builder.environment()
        // 保持与原生 Android 壳完全一致的数据与工作区路径，确保同签名覆盖升级数据不丢失。
        env["CODA_MOBILE_DATA_DIR"] = File(appContext.filesDir, "data").absolutePath
        env["CODA_MOBILE_NATIVE"] = "1"
        env["CODA_MOBILE_DEVICE_NAME"] = "${Build.MANUFACTURER} ${Build.MODEL}".trim()
        val androidId = runCatching {
          Settings.Secure.getString(appContext.contentResolver, Settings.Secure.ANDROID_ID)
        }.getOrNull()?.trim()
        if (!androidId.isNullOrEmpty() && androidId != "9774d56d682e549c") {
          env["CODA_DEVICE_UNIQUE_ID"] = "android:$androidId"
        }
        env["TMPDIR"] = appContext.cacheDir.absolutePath
        env["HOME"] = appContext.filesDir.absolutePath
        env["SHELL"] = "/system/bin/sh"
        val oldPath = env["PATH"]
        env["PATH"] = "$nativeDirectory:${oldPath ?: "/system/bin"}"
        val process: Process
        synchronized(processLock) {
          if (myRunId != runId) return
          process = builder.start()
          bunProcess = process
          sendLifecycleLocked()
          starting = false
          mainHandler.removeCallbacks(startupTimeout)
          mainHandler.postDelayed(startupTimeout, 60000)
        }
        val outputTail = StringBuilder()
        val readerThread = Thread({
          try {
            BufferedReader(InputStreamReader(process.inputStream, StandardCharsets.UTF_8)).use { reader ->
              while (true) {
                val line = reader.readLine() ?: break
                if (line.startsWith(preparePrefix) || line.startsWith(idlePrefix)) {
                  val preparing = line.startsWith(preparePrefix)
                  val prefix = if (preparing) preparePrefix else idlePrefix
                  val rawId = line.substring(prefix.length).trim()
                  val id = if (rawId.isNotEmpty() && rawId.all { it in '0'..'9' }) rawId.toLongOrNull() else null
                  if (id != null && id > 0) {
                    mainHandler.post {
                      if (preparing) prepareActivity(myRunId, id) else confirmIdle(myRunId, id)
                    }
                  }
                  continue
                }
                if (line.startsWith(activityPrefix)) {
                  val rawCount = line.substring(activityPrefix.length).trim()
                  val count = if (rawCount.isNotEmpty() && rawCount.all { it in '0'..'9' }) rawCount.toIntOrNull() else null
                  if (count != null) {
                    mainHandler.post { updateActivityCount(myRunId, count) }
                  }
                  continue
                }
                if (!line.startsWith(urlPrefix)) {
                  Log.i("CODAMobile", line)
                  if (sourceLineRegex.matches(line)) continue
                  synchronized(outputTail) {
                    outputTail.append(line, maxOf(0, line.length - 8191), line.length).append('\n')
                    if (outputTail.length > 8192) outputTail.delete(0, outputTail.length - 8192)
                  }
                  continue
                }
                val url = Uri.parse(line.substring(urlPrefix.length))
                if (!isValidBootstrapUrl(url)) {
                  throw IOException("Bun 返回了无效的本地服务地址")
                }
                synchronized(processLock) {
                  if (myRunId != runId || localOrigin != null || !process.isAlive) continue
                  localOrigin = url
                  mainHandler.removeCallbacks(startupTimeout)
                  Log.i("CODAMobile", "Bun ready on port ${url.port}")
                  mainHandler.post {
                    val listener = synchronized(processLock) {
                      if (myRunId == runId && lastError == null && process.isAlive) currentListener else null
                    }
                    listener?.onBunReady(url)
                  }
                }
              }
            }
          } catch (error: Exception) {
            val active = synchronized(processLock) { myRunId == runId && process.isAlive }
            if (active) {
              failRun(myRunId, "读取本地 Bun 服务日志失败：${error.message}", error)
            }
          }
        }, "mobileBunOutput")
        readerThread.start()
        val exitCode = process.waitFor()
        mainHandler.removeCallbacks(startupTimeout)
        if (!isRunCanceled(myRunId)) {
          // ACT: 子进程可能继承输出管道，退出提示最多等待 200ms 排空日志。
          try {
            readerThread.join(200)
          } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
          }
          val output = synchronized(outputTail) { outputTail.toString().trim() }
          val suffix = if (output.isEmpty()) "。请通过 Logcat 查看 CODAMobile 日志。" else "\n\n$output"
          failRun(myRunId, "Bun 已退出，退出码：$exitCode$suffix", null)
        }
      } catch (error: Exception) {
        failRun(myRunId, "无法启动本地 Bun 服务：${error.message}", error)
      }
    }

    private fun updateActivityCount(myRunId: Long, count: Int) {
      val listener = synchronized(processLock) {
        if (myRunId != runId) return
        activityCount = count
        currentListener
      }
      // 计数只更新通知；是否可退出只接受关闭任务入口后的带版本空闲确认。
      if (count == 0) serviceInstance?.stopForegroundNow()
      if (count == 0 || serviceInstance?.isForeground == true) listener?.onActivityCountChanged(count)
    }

    private fun failRun(myRunId: Long, message: String, error: Exception?) {
      val shouldHandle = synchronized(processLock) {
        if (myRunId != runId || lastError != null) {
          false
        } else {
          stopBunLocked()
          lastError = message
          true
        }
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
      listener?.onBunError(message, error)
      if (!attached) {
        serviceInstance?.stopSelf()
      }
    }

    private fun stopBunLocked() {
      runId++
      starting = false
      localOrigin = null
      activityCount = 0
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

  private var isForeground = false

  override fun onCreate() {
    super.onCreate()
    serviceInstance = this
    syncServiceState()
  }

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    serviceInstance = this
    syncServiceState()
    return START_NOT_STICKY
  }

  override fun onBind(intent: Intent?): IBinder? = null

  override fun onTaskRemoved(rootIntent: Intent?) {
    super.onTaskRemoved(rootIntent)
    synchronized(processLock) {
      // 快速重开后旧任务的移除回调可能才送达，不关闭已经恢复前台的 Activity。
      if (activityResumed) return
      activityAttached = false
      activityResumed = false
      currentListener = null
      lifecycleRevision++
      sendLifecycleLocked()
    }
    stopServiceWithoutProcess()
  }

  override fun onDestroy() {
    if (serviceInstance === this) {
      serviceInstance = null
    }
    isForeground = false
    // 系统停止普通 Service 不代表 Bun 空闲；返回 Activity 后在 onResume 重建服务。
    super.onDestroy()
  }

  private fun syncServiceState() {
    var count = 0
    var shouldStop = false
    synchronized(processLock) {
      if (activityAttached && localOrigin == null && lastError == null && !starting && !restarting && bunProcess == null) {
        startBunLocked(applicationContext)
      }
      count = activityCount
      if (!activityAttached && count == 0 && !starting && !restarting && bunProcess == null) {
        shouldStop = true
      }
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
