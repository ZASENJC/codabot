import axios from "axios";
import type { NodeAsrHost } from "@coda/nodes-scaffold/nodeAsr";

const headers = { "x-coda-workspace": "1" };
let status: ReturnType<NodeAsrHost["status"]> | undefined;
window.addEventListener("coda:audio-transcription-updated", () => { status = undefined; });

// 节点按钮与 Work 工具共用同一入口和配置，不各自选择识别引擎。
export const workspaceAudioTranscription: NodeAsrHost = {
  status() {
    return status ??= axios.get("/api/workspaces/audio/capabilities", { headers })
      .then(response => {
        if (response.data.code !== 200 || typeof response.data.data?.supported !== "boolean") throw new Error(response.data.message || "转写能力返回格式无效");
        return response.data.data;
      })
      .catch(cause => { status = undefined; throw cause; });
  },
  async transcribe(directory, path, { lang, signal }) {
    try {
      const { data } = await axios.post("/api/workspaces/audio/transcribe", { directory, path, lang }, { signal, headers });
      if (data.code !== 200 || typeof data.data?.text !== "string") throw new Error(data.message || "本机转写返回格式无效");
      return data.data.text;
    } catch (cause) {
      signal?.throwIfAborted();
      if (axios.isAxiosError(cause) && typeof cause.response?.data?.message === "string") throw new Error(cause.response.data.message, { cause });
      throw cause;
    }
  },
};
