import { computed, onScopeDispose, ref, watch } from "vue";
import { toast } from "@/components/ui/toast";
import type { BrowserAsrState } from "@coda/asr";
import { haptic } from "@/lib/haptics";
import { createSpeech, isSpeechSupported, type SpeechSession } from "@/lib/speechInput";
import type xSender from "x-sender";

// 松开后怎么处理识别文字：send 直接发送，text 填回输入框，cancel 放弃。
export type VoiceIntent = "send" | "text" | "cancel";
// 手机语音胶囊左右两侧目标区的触发距离（docs/mobileCodaDesign.md §3.3）。
const intentDistance = 72;

export default function useVoiceInput(options: {
  getSender: () => xSender | undefined;
  active: () => boolean;
  disabled: () => boolean;
  locked: () => boolean;
  onStart: () => void;
  /** 手机语音胶囊：松开默认直接发送，按住时左右拖动改为取消或转文字。 */
  capsule?: boolean;
  /** 语音发送：识别文字已填进输入框，由调用方发送。 */
  onSend?: () => void;
}) {
  const voiceSupported = isSpeechSupported();
  const voiceState = ref<BrowserAsrState>("idle");
  const voiceText = ref("");
  const voiceLevel = ref(0);
  const voiceIntent = ref<VoiceIntent>(options.capsule ? "send" : "text");
  const voiceActive = computed(() => voiceState.value !== "idle");
  const voiceButtonLabel = computed(() => !voiceSupported ? "当前浏览器不支持原生语音识别" : voiceActive.value ? "取消语音输入" : "长按输入框语音输入，也可点击开始");
  let voiceAsr: SpeechSession | undefined;
  let voicePress: { pointerId: number; x: number; y: number; timer: number } | undefined;
  // 语音模式里跟随手指的那次按压：记下起点，左右拖动切换松开后的处理方式。
  let voiceDrag: { pointerId: number; x: number } | undefined;
  let voiceFinalText = "";
  let meterRun = 0;
  let meterFrame = 0;
  let meterStream: MediaStream | undefined;
  let meterContext: AudioContext | undefined;

  function stopVoiceMeter() {
    meterRun++;
    cancelAnimationFrame(meterFrame);
    meterFrame = 0;
    voiceLevel.value = 0;
    meterStream?.getTracks().forEach(track => track.stop());
    meterStream = undefined;
    const context = meterContext;
    meterContext = undefined;
    if (context && context.state !== "closed") void context.close().catch(error => console.warn("关闭麦克风音量采集失败", error));
  }

  async function startVoiceMeter(asr: SpeechSession) {
    stopVoiceMeter();
    const run = meterRun;
    try {
      if (!navigator.mediaDevices?.getUserMedia || typeof AudioContext === "undefined") throw new Error("当前环境无法读取麦克风音量");
      const context = new AudioContext();
      meterContext = context;
      const media = await navigator.mediaDevices.getUserMedia({ audio: true });
      if (run !== meterRun || voiceAsr !== asr) {
        media.getTracks().forEach(track => track.stop());
        return;
      }
      meterStream = media;
      if (context.state === "suspended") await context.resume();
      if (run !== meterRun || voiceAsr !== asr) return;
      const analyser = context.createAnalyser();
      analyser.fftSize = 512;
      context.createMediaStreamSource(media).connect(analyser);
      const samples = new Uint8Array(analyser.fftSize);
      let lastUpdate = 0;
      function updateLevel(now: number) {
        if (run !== meterRun) return;
        try {
          if (now - lastUpdate >= 1000 / 30) {
            lastUpdate = now;
            analyser.getByteTimeDomainData(samples);
            let sum = 0;
            for (const sample of samples) sum += ((sample - 128) / 128) ** 2;
            const rms = Math.sqrt(sum / samples.length);
            const level = Math.max(0, Math.min(1, (20 * Math.log10(Math.max(rms, 0.0001)) + 60) / 48));
            voiceLevel.value = Math.max(level, voiceLevel.value * 0.75);
          }
          meterFrame = requestAnimationFrame(updateLevel);
        } catch (error) {
          stopVoiceMeter();
          console.warn("无法读取麦克风音量", error);
        }
      }
      meterFrame = requestAnimationFrame(updateLevel);
    } catch (error) {
      if (run !== meterRun) return;
      stopVoiceMeter();
      console.warn("无法读取麦克风音量", error);
    }
  }

  function clearVoicePress() {
    if (voicePress) window.clearTimeout(voicePress.timer);
    voicePress = undefined;
  }

  function armVoiceInput(event: PointerEvent) {
    const sender = options.getSender();
    // 输入框有文字时长按交给系统光标和选区，只有空输入框长按才开始语音。
    if (event.button !== 0 || !event.isPrimary || options.locked() || !options.active() || !sender || sender.chatEditor.isComposition ||
      !sender.isEmpty(false) || (event.target instanceof Element && event.target.closest("[data-agent-mention]"))) return;
    clearVoicePress();
    const pointerId = event.pointerId;
    const x = event.clientX;
    voicePress = {
      pointerId, x, y: event.clientY,
      timer: window.setTimeout(() => {
        if (options.capsule) voiceDrag = { pointerId, x };
        startVoiceInput();
      }, 450),
    };
  }

  function moveVoicePress(event: PointerEvent) {
    if (voicePress?.pointerId === event.pointerId && !voiceActive.value && Math.hypot(event.clientX - voicePress.x, event.clientY - voicePress.y) > 8) clearVoicePress();
    if (!voiceDrag || voiceDrag.pointerId !== event.pointerId || !voiceActive.value || voiceState.value === "stopping") return;
    // 按住说话时手指的移动不交给页面（不滚动、不选字），只用来切换松开后的处理方式。
    if (event.cancelable) event.preventDefault();
    const offset = event.clientX - voiceDrag.x;
    const next: VoiceIntent = offset <= -intentDistance ? "cancel" : offset >= intentDistance ? "text" : "send";
    if (next === voiceIntent.value) return;
    voiceIntent.value = next;
    haptic("tap");
  }

  function stopVoiceInput() {
    clearVoicePress();
    stopVoiceMeter();
    try {
      voiceAsr?.stop();
    } catch (error) {
      cancelVoiceInput();
      toast.warning(error instanceof Error ? error.message : "无法结束语音识别");
    }
  }

  // 触屏上按住说话时拦下 touchmove，浏览器就不会把这次按压当作滚动而发出 pointercancel（那会直接取消语音）。
  function blockVoiceTouch(event: TouchEvent) {
    if (voiceDrag && voiceActive.value && event.cancelable) event.preventDefault();
  }

  function releaseVoicePress(event: PointerEvent) {
    const owned = voicePress?.pointerId === event.pointerId || voiceDrag?.pointerId === event.pointerId;
    voiceDrag = undefined;
    if (!owned) return;
    if (voiceIntent.value === "cancel" && voiceActive.value) cancelVoiceInput();
    else stopVoiceInput();
  }

  function cancelVoiceInput(event?: Event) {
    if (event instanceof KeyboardEvent && event.key !== "Escape") return;
    if (event?.type === "visibilitychange" && !document.hidden) return;
    if (event instanceof KeyboardEvent && voiceActive.value) event.preventDefault();
    clearVoicePress();
    stopVoiceMeter();
    voiceDrag = undefined;
    const asr = voiceAsr;
    voiceAsr = undefined;
    voiceState.value = "idle";
    voiceText.value = "";
    voiceFinalText = "";
    voiceIntent.value = options.capsule ? "send" : "text";
    try {
      asr?.destroy();
    } catch (error) {
      console.warn("关闭语音识别失败", error);
    }
  }

  function startVoiceInput() {
    const instance = options.getSender();
    if (!instance || options.locked() || !options.active() || instance.chatEditor.isComposition) return;
    if (!voiceSupported) {
      clearVoicePress();
      toast.warning("当前浏览器或 WebView 不支持原生语音识别");
      return;
    }
    try {
      let position = { ...instance.getCurrentNode() };
      const selection = window.getSelection();
      if (selection?.focusNode && instance.chatElement.richText.contains(selection.focusNode)) {
        for (const line of instance.chatEditor.NODES) for (const tag of line.children) {
          if ((tag.type !== "Write" && tag.type !== "Input") || !tag.$el.contains(selection.focusNode)) continue;
          const range = document.createRange();
          range.selectNodeContents(tag.$el);
          range.setEnd(selection.focusNode, selection.focusOffset);
          position = { node: selection.focusNode, instance: tag, offset: range.toString().length };
        }
      }
      const asr = createSpeech({
        lang: "zh-CN",
        continuous: true,
        onLevel(level) {
          if (voiceAsr !== asr) return;
          voiceLevel.value = Math.max(level, voiceLevel.value * 0.75);
        },
        onStateChange(state) {
          if (voiceAsr !== asr || state === "destroyed") return;
          if (state === "idle") void finishVoiceInput(asr, instance, position);
          else voiceState.value = state;
        },
        onResult({ text, finalText }) {
          if (voiceAsr !== asr) return;
          voiceText.value = text;
          voiceFinalText = finalText;
        },
        onError({ code, message }) {
          if (voiceAsr !== asr) return;
          console.warn("浏览器原生语音识别失败", { code, message, userAgent: navigator.userAgent });
          const errors: Record<string, string> = {
            "not-allowed": "麦克风权限未获允许，请在浏览器或系统设置中开启",
            "service-not-allowed": "当前浏览器或 WebView 未允许语音识别服务",
            "audio-capture": "无法使用麦克风，请检查设备连接和占用情况",
            "no-speech": "未检测到语音，请长按后说话",
            "network": "浏览器内置语音服务连接失败（network），请检查该服务的网络访问",
            "language-not-supported": "当前语音识别服务不支持中文",
            "permission": "需要麦克风权限，允许后再长按说话",
            "unavailable": "这台设备没有可用的语音识别服务",
            "busy": "语音识别服务正忙，请稍后再试",
          };
          cancelVoiceInput();
          toast.warning(errors[code] ?? `语音识别失败：${message}`);
        },
      });
      voiceAsr = asr;
      voiceText.value = "";
      voiceFinalText = "";
      voiceIntent.value = options.capsule ? "send" : "text";
      options.onStart();
      // 手机胶囊：收起软键盘，按住期间只听声音。
      if (options.capsule && document.activeElement instanceof HTMLElement) document.activeElement.blur();
      asr.start();
      haptic("long");
      if (!asr.reportsLevel) void startVoiceMeter(asr);
    } catch (error) {
      cancelVoiceInput();
      toast.warning(error instanceof Error ? error.message : "无法启动语音识别");
    }
  }

  async function finishVoiceInput(asr: SpeechSession, instance: xSender, position: ReturnType<xSender["getCurrentNode"]>) {
    const text = voiceFinalText;
    const intent = voiceIntent.value;
    stopVoiceMeter();
    clearVoicePress();
    voiceDrag = undefined;
    voiceState.value = "stopping";
    try {
      asr.destroy();
      if (intent === "cancel" || options.getSender() !== instance || !options.active() || options.disabled()) return;
      if (!text) {
        if (options.capsule) toast.warning("没有听清，请按住输入框再说一次");
        return;
      }
      instance.enable();
      if (instance.chatElement.richText.contains(position.instance.$el)) position.instance.focus(Math.min(position.offset, position.instance.$el.textContent?.length ?? 0));
      else instance.focus("last");
      await instance.setText(text);
      // 语音发送：等编辑器把文字吐进草稿后交给调用方发送；转文字则留在输入框里等主人修改。
      if (intent === "send" && options.onSend) {
        await instance.nextTick();
        // 先退出语音状态（语音中输入是锁住的），再交给调用方发送。
        if (voiceAsr === asr) resetVoiceState();
        options.onSend();
        // 发送后收起为回填文字而弹出的软键盘，回到看回复的状态。
        if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
      }
    } catch (error) {
      toast.error(error instanceof Error ? error.message : "语音文字回填失败");
    } finally {
      if (voiceAsr === asr) resetVoiceState();
    }
  }

  function resetVoiceState() {
    voiceAsr = undefined;
    voiceText.value = "";
    voiceFinalText = "";
    voiceState.value = "idle";
    voiceIntent.value = options.capsule ? "send" : "text";
  }

  watch([options.active, options.disabled], ([active, disabled]) => {
    if (!active || disabled) cancelVoiceInput();
  }, { flush: "sync" });
  window.addEventListener("pointermove", moveVoicePress, { capture: true, passive: false });
  window.addEventListener("touchmove", blockVoiceTouch, { capture: true, passive: false });
  window.addEventListener("pointerup", releaseVoicePress, true);
  window.addEventListener("pointercancel", cancelVoiceInput, true);
  window.addEventListener("blur", cancelVoiceInput);
  window.addEventListener("keydown", cancelVoiceInput);
  document.addEventListener("visibilitychange", cancelVoiceInput);
  onScopeDispose(() => {
    cancelVoiceInput();
    window.removeEventListener("pointermove", moveVoicePress, { capture: true });
    window.removeEventListener("touchmove", blockVoiceTouch, { capture: true });
    window.removeEventListener("pointerup", releaseVoicePress, true);
    window.removeEventListener("pointercancel", cancelVoiceInput, true);
    window.removeEventListener("blur", cancelVoiceInput);
    window.removeEventListener("keydown", cancelVoiceInput);
    document.removeEventListener("visibilitychange", cancelVoiceInput);
  });

  return { voiceSupported, voiceState, voiceText, voiceActive, voiceButtonLabel, voiceLevel, voiceIntent, armVoiceInput, startVoiceInput, stopVoiceInput, clearVoicePress, cancelVoiceInput };
}
