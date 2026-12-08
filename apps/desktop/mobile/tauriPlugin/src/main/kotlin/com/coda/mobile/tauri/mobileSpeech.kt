package com.coda.mobile.tauri

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.SystemClock
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import android.util.Log
import android.webkit.WebView
import androidx.core.app.ActivityCompat
import org.json.JSONObject

// 长按语音的原生识别桥（docs/mobileCodaDesign.md M-D6）：页面经 window.codaNative.speech* 调用，
// 结果、音量与状态经页面事件 codaSpeech 回传。只对本机宿主页面开放，同一时刻只有一个会话。
// 按住期间系统识别器遇到停顿会自行结束：没有收到停止指令时把已确认的文字累计下来并重新开始收音，
// 松开（speechStop）后才交出最终文字。
internal class mobileSpeech(
  private val activityProvider: () -> Activity,
  private val mainHandler: Handler,
  private val webView: () -> WebView?,
  private val isLocalPage: () -> Boolean,
) {
  private val activity: Activity
    get() = activityProvider()

  private var recognizer: SpeechRecognizer? = null
  private var usingOnDevice = false
  private val onDeviceUnsupportedLangs = HashSet<String>()
  private var listenTurn = 0L
  private var session: String? = null
  private var lang = "zh-CN"
  private var committed = ""
  private var partial = ""
  private var stopping = false
  private var listening = false
  private var lastLevelAt = 0L
  private var sequence = 0L

  fun available(): Boolean {
    if (SpeechRecognizer.isRecognitionAvailable(activity)) return true
    return Build.VERSION.SDK_INT >= 31 && SpeechRecognizer.isOnDeviceRecognitionAvailable(activity)
  }

  // 在调用线程生成会话号并立即返回，识别器在主线程创建；新会话先取消旧会话。
  fun start(requestedLang: String?): String {
    val id = "s${SystemClock.elapsedRealtime()}-${++sequence}"
    val language = requestedLang?.takeIf { it.matches(Regex("^[A-Za-z]{2,3}(-[A-Za-z0-9]{2,8})*$")) } ?: "zh-CN"
    mainHandler.post { begin(id, language) }
    return id
  }

  fun stop() {
    mainHandler.post {
      val id = session ?: return@post
      if (stopping) return@post
      stopping = true
      emit(JSONObject().put("type", "state").put("state", "stopping"))
      val active = recognizer
      // 两段收音之间（刚结束、还没重新开始）没有在听的识别器，直接交出已累计的文字。
      if (active == null || !listening) {
        finish()
        return@post
      }
      try {
        active.stopListening()
      } catch (error: RuntimeException) {
        Log.w("CODAMobile", "Unable to stop speech recognizer", error)
        finish()
        return@post
      }
      // 识别服务迟迟不回最终结果时，按已有文字结束，不让胶囊一直停在「正在识别」。
      mainHandler.postDelayed({ if (session == id) finish() }, 5000)
    }
  }

  fun cancel() {
    mainHandler.post { teardown(notify = true) }
  }

  fun release() {
    teardown(notify = false)
  }

  private fun begin(id: String, language: String) {
    teardown(notify = true)
    session = id
    lang = language
    committed = ""
    partial = ""
    stopping = false
    if (activity.isFinishing || activity.isDestroyed || !isLocalPage()) {
      fail("forbidden", "当前页面不能使用语音识别")
      return
    }
    if (activity.checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
      try {
        ActivityCompat.requestPermissions(activity, arrayOf(Manifest.permission.RECORD_AUDIO), 5)
      } catch (error: RuntimeException) {
        Log.w("CODAMobile", "Unable to request microphone permission", error)
      }
      fail("permission", "需要麦克风权限，允许后再长按说话")
      return
    }
    if (!available()) {
      fail("unavailable", "这台设备没有可用的语音识别服务")
      return
    }
    emit(JSONObject().put("type", "state").put("state", "starting"))
    listen()
  }

  private fun canUseOnDevice(language: String): Boolean {
    return Build.VERSION.SDK_INT >= 31 &&
      language !in onDeviceUnsupportedLangs &&
      SpeechRecognizer.isOnDeviceRecognitionAvailable(activity)
  }

  private fun listen() {
    val created = recognizer ?: run {
      if (canUseOnDevice(lang)) {
        try {
          usingOnDevice = true
          SpeechRecognizer.createOnDeviceSpeechRecognizer(activity)
        } catch (error: RuntimeException) {
          Log.w("CODAMobile", "Unable to create on-device speech recognizer, falling back", error)
          onDeviceUnsupportedLangs.add(lang)
          usingOnDevice = false
          null
        }
      } else {
        usingOnDevice = false
        null
      } ?: if (SpeechRecognizer.isRecognitionAvailable(activity)) {
        try {
          usingOnDevice = false
          SpeechRecognizer.createSpeechRecognizer(activity)
        } catch (error: RuntimeException) {
          Log.w("CODAMobile", "Unable to create speech recognizer", error)
          fail("unavailable", "这台设备没有可用的语音识别服务")
          return
        }
      } else {
        fail("unavailable", "这台设备没有可用的语音识别服务")
        return
      }
    }
    recognizer = created
    val turn = ++listenTurn
    created.setRecognitionListener(createListener(created, turn))
    val intent = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
      .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
      .putExtra(RecognizerIntent.EXTRA_LANGUAGE, lang)
      .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
      .putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1)
      .putExtra(RecognizerIntent.EXTRA_CALLING_PACKAGE, activity.packageName)
    try {
      created.startListening(intent)
      listening = true
    } catch (error: RuntimeException) {
      Log.w("CODAMobile", "Unable to start speech recognizer", error)
      fail("unavailable", "语音识别启动失败")
    }
  }

  private fun createListener(owner: SpeechRecognizer, turn: Long) = object : RecognitionListener {
    private fun isCurrent(): Boolean = session != null && recognizer === owner && listenTurn == turn

    override fun onReadyForSpeech(params: Bundle?) {
      if (isCurrent() && !stopping) emit(JSONObject().put("type", "state").put("state", "listening"))
    }

    override fun onBeginningOfSpeech() {}

    override fun onRmsChanged(rmsdB: Float) {
      if (!isCurrent()) return
      val now = SystemClock.elapsedRealtime()
      if (now - lastLevelAt < 33) return
      lastLevelAt = now
      val level = ((rmsdB + 2f) / 12f).coerceIn(0f, 1f)
      emit(JSONObject().put("type", "level").put("level", level.toDouble()))
    }

    override fun onBufferReceived(buffer: ByteArray?) {}

    override fun onEndOfSpeech() {}

    override fun onError(error: Int) {
      if (!isCurrent()) return
      listening = false
      // 按住期间的停顿与空结果不算失败，接着收音；松开后的空结果按已累计的文字结束。
      val silent = error == SpeechRecognizer.ERROR_NO_MATCH || error == SpeechRecognizer.ERROR_SPEECH_TIMEOUT
      if (silent && !stopping) {
        restart()
        return
      }
      if (silent || stopping && error == SpeechRecognizer.ERROR_CLIENT) {
        finish()
        return
      }
      // 端侧识别器未下载当前语言的离线语音包时会报 12 / 13，自动切回系统默认识别服务继续收音。
      val langMissing = error == SpeechRecognizer.ERROR_LANGUAGE_NOT_SUPPORTED || error == SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE
      if (usingOnDevice && langMissing && SpeechRecognizer.isRecognitionAvailable(activity)) {
        onDeviceUnsupportedLangs.add(lang)
        usingOnDevice = false
        ++listenTurn
        val stale = recognizer
        recognizer = null
        if (stale != null) {
          try {
            stale.cancel()
            stale.destroy()
          } catch (e: RuntimeException) {
            Log.w("CODAMobile", "Unable to release on-device speech recognizer", e)
          }
        }
        if (stopping) finish() else listen()
        return
      }
      val (code, message) = when (error) {
        SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS -> "permission" to "需要麦克风权限，允许后再长按说话"
        SpeechRecognizer.ERROR_AUDIO -> "audio-capture" to "无法使用麦克风，请检查是否被其他应用占用"
        SpeechRecognizer.ERROR_NETWORK, SpeechRecognizer.ERROR_NETWORK_TIMEOUT -> "network" to "语音识别服务连接失败，请检查网络"
        SpeechRecognizer.ERROR_RECOGNIZER_BUSY -> "busy" to "语音识别服务正忙，请稍后再试"
        SpeechRecognizer.ERROR_LANGUAGE_NOT_SUPPORTED, SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE -> "language-not-supported" to "语音识别服务不支持当前语言"
        else -> "unknown" to "语音识别失败（$error）"
      }
      fail(code, message)
    }

    override fun onResults(results: Bundle?) {
      if (!isCurrent()) return
      listening = false
      committed = join(committed, best(results))
      partial = ""
      if (stopping) finish() else {
        emitText(false)
        restart()
      }
    }

    override fun onPartialResults(partialResults: Bundle?) {
      if (!isCurrent()) return
      partial = best(partialResults)
      emitText(false)
    }

    override fun onEvent(eventType: Int, params: Bundle?) {}
  }

  private fun restart() {
    listening = false
    ++listenTurn
    val id = session
    try {
      recognizer?.cancel()
    } catch (error: RuntimeException) {
      Log.w("CODAMobile", "Unable to reset speech recognizer", error)
    }
    mainHandler.post {
      if (session != id || id == null) return@post
      if (stopping) finish() else listen()
    }
  }

  private fun finish() {
    if (session == null) return
    listening = false
    committed = join(committed, partial)
    partial = ""
    emitText(true)
    teardown(notify = true)
  }

  private fun fail(code: String, message: String) {
    emit(JSONObject().put("type", "error").put("code", code).put("message", message))
    teardown(notify = true)
  }

  private fun teardown(notify: Boolean) {
    ++listenTurn
    val active = recognizer
    recognizer = null
    usingOnDevice = false
    if (active != null) {
      try {
        active.cancel()
        active.destroy()
      } catch (error: RuntimeException) {
        Log.w("CODAMobile", "Unable to release speech recognizer", error)
      }
    }
    if (session != null && notify) emit(JSONObject().put("type", "state").put("state", "idle"))
    session = null
    stopping = false
    listening = false
  }

  private fun emitText(final: Boolean) {
    emit(JSONObject().put("type", "result").put("text", join(committed, partial)).put("finalText", committed).put("final", final))
  }

  private fun emit(detail: JSONObject) {
    val id = session ?: return
    detail.put("session", id)
    val view = webView() ?: return
    if (!isLocalPage()) return
    // JSONObject.toString() 已转义成合法的 JS 对象字面量，不拼接任何页面可控的代码。
    view.evaluateJavascript("window.dispatchEvent(new CustomEvent('codaSpeech',{detail:$detail}))", null)
  }

  private fun best(bundle: Bundle?): String =
    bundle?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull()?.trim().orEmpty()

  // 中文直接相接，其他语言按词加空格。
  private fun join(left: String, right: String): String {
    if (left.isEmpty()) return right
    if (right.isEmpty()) return left
    val cjk = Regex("[\\u3000-\\u9fff\\uff00-\\uffef]")
    val glue = if (cjk.containsMatchIn(left.takeLast(1)) || cjk.containsMatchIn(right.take(1))) "" else " "
    return left + glue + right
  }
}
