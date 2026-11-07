import { computed, inject, onScopeDispose, ref } from "vue";
import { isBrowserAudioAsrSupported, transcribeBrowserAudio, type BrowserAudioAsrOptions } from "@coda/asr";
import { useNodeFiles } from "./workspaceFiles";

export { createBrowserAsr, isBrowserAsrSupported, isBrowserAudioAsrSupported } from "@coda/asr";
export type { BrowserAsrState, BrowserAsrResult, BrowserAsrError, BrowserAsrOptions, BrowserAudioAsrOptions } from "@coda/asr";

export type NodeAsrHost = {
  status(): Promise<{ supported: boolean; reason?: string; label?: string; browserFallback?: boolean }>;
  transcribe(directory: string, path: string, options: BrowserAudioAsrOptions): Promise<string>;
};

export function useNodeAsr() {
  const files = useNodeFiles();
  const native = inject<NodeAsrHost | undefined>("nodeAsrHost", undefined);
  const getDirectory = inject<(() => string) | undefined>("workspaceDirectory", undefined);
  const nativeSupported = ref(false);
  const reason = ref("");
  const label = ref("本机音频转写");
  const browserFallback = ref(true);
  const browserSupported = isBrowserAudioAsrSupported();
  const lifetime = new AbortController();
  let revision = 0;
  let ready: Promise<void> | undefined;
  function refresh() {
    const current = ++revision;
    nativeSupported.value = false;
    ready = native?.status().then(status => {
      if (lifetime.signal.aborted || current !== revision) return;
      nativeSupported.value = status.supported;
      browserFallback.value = status.browserFallback !== false;
      label.value = status.label || "本机音频转写";
      reason.value = status.reason ?? "";
    }, error => {
      if (lifetime.signal.aborted || current !== revision) return;
      browserFallback.value = false;
      reason.value = error instanceof Error ? error.message : "无法读取本机转写能力";
    });
  }
  refresh();
  window.addEventListener("coda:audio-transcription-updated", refresh);
  onScopeDispose(() => {
    lifetime.abort();
    window.removeEventListener("coda:audio-transcription-updated", refresh);
  });
  const supported = computed(() => nativeSupported.value || browserSupported && browserFallback.value);
  const title = computed(() => nativeSupported.value
    ? label.value
    : browserSupported && browserFallback.value ? "音频转文本" : reason.value || "当前执行设备和浏览器均不支持音频转写");

  return {
    supported,
    title,
    async transcribe(path: string, options: BrowserAudioAsrOptions = {}) {
      const signal = options.signal ? AbortSignal.any([lifetime.signal, options.signal]) : lifetime.signal;
      const directory = getDirectory?.();
      const workspaceFiles = files.getWorkspaceFiles();
      await ready;
      signal.throwIfAborted();
      if (nativeSupported.value && native) {
        if (!directory) throw new Error("当前工作台未提供工作区目录");
        return native.transcribe(directory, path, { ...options, signal });
      }
      if (!browserFallback.value || !browserSupported) throw new Error(reason.value || "当前浏览器暂不支持音频转文本");
      const content = await workspaceFiles.read(path);
      signal.throwIfAborted();
      if (!content.byteLength || content.byteLength > 100 * 1024 * 1024) throw new Error("音频不能为空且不能超过 100 MB");
      const url = URL.createObjectURL(new Blob([content]));
      try {
        return await transcribeBrowserAudio(url, { ...options, signal });
      } finally {
        URL.revokeObjectURL(url);
      }
    },
  };
}
