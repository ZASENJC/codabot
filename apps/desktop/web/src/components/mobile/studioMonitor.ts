import { onBeforeUnmount, ref, watch, type Ref } from "vue";
import axios from "axios";
import { ElNotification } from "element-plus";
import "element-plus/es/components/notification/style/css";

// 创作任务的后台监控：离开创作页或切到其他应用再回来，仍按原任务 ID 跟踪执行设备上的任务，结束时提示一次。
// 只读任务列表，不重发、不恢复；任务本身由执行设备运行（手机本机由前台服务保活，连接电脑时在电脑上运行）。
type TaskState = "submitting" | "queued" | "running" | "recovering" | "succeeded" | "failed" | "cancelled" | "unknown";
type TaskRecord = { requestId: string; state: TaskState; mediaType: string; kind?: "music"; prompt?: string; result?: { code: number; message?: string } };

const headers = { "x-coda-desktop": "1", "x-coda-workspace": "1" };
const pendingStates = new Set<TaskState>(["submitting", "queued", "running", "recovering"]);
const mediaLabels: Record<string, string> = { image: "图片", video: "视频", audio: "音频" };
const activeInterval = 5_000;
const idleInterval = 30_000;

function notify(record: TaskRecord, open: (requestId: string) => void) {
  const label = record.kind === "music" ? "音乐" : mediaLabels[record.mediaType] ?? "媒体";
  const title = record.state === "succeeded" ? `${label}已生成` : record.state === "failed" ? `${label}生成失败`
    : record.state === "cancelled" ? `${label}任务已取消` : `${label}任务结果待确认`;
  const prompt = (record.prompt ?? "").trim();
  const detail = record.state === "failed" && record.result?.message ? record.result.message : record.state === "unknown" ? "请到创作页查询原任务，勿重复提交" : "";
  const notification = ElNotification({
    title,
    message: [prompt.length > 40 ? `${prompt.slice(0, 40)}…` : prompt, detail].filter(Boolean).join("\n"),
    type: record.state === "succeeded" ? "success" : record.state === "failed" ? "error" : "warning",
    customClass: "studioNotification",
    duration: 6000,
    onClick: () => { notification.close(); open(record.requestId); },
  });
}

export function useStudioMonitor(options: { directory: Ref<string | undefined>; studioOpen: () => boolean; openStudio: (requestId: string) => void }) {
  const running = ref(0);
  let pending = new Map<string, TaskState>();
  // 首次查询作为基线不提示；之后新出现且已结束的任务（例如提交后马上切走、回来时已完成）也提示一次。
  let seen: Set<string> | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let polling = false;
  let stopped = false;

  function schedule(delay = pending.size ? activeInterval : idleInterval) {
    clearTimeout(timer);
    if (!stopped) timer = setTimeout(() => void poll(), delay);
  }

  async function poll() {
    const directory = options.directory.value;
    if (stopped || polling || !directory || document.hidden) return schedule();
    polling = true;
    try {
      const { data } = await axios.get<{ data: TaskRecord[] }>("/api/ai/media/tasks/list", { params: { directory, limit: 50 }, headers, timeout: 15_000 });
      if (stopped || directory !== options.directory.value) return;
      const next = new Map<string, TaskState>();
      const records = Array.isArray(data.data) ? data.data : [];
      for (const record of records) {
        if (pendingStates.has(record.state)) next.set(record.requestId, record.state);
        else if (seen && (pending.has(record.requestId) || !seen.has(record.requestId)) && !options.studioOpen()) notify(record, options.openStudio);
      }
      seen = new Set([...(seen ?? []), ...records.map(record => record.requestId)]);
      pending = next;
      running.value = next.size;
    } catch {
      // 只读查询，临时失败等下一轮。
    } finally {
      polling = false;
      schedule();
    }
  }

  const refresh = () => { if (!document.hidden) void poll(); };
  watch(options.directory, () => { pending = new Map(); seen = undefined; running.value = 0; void poll(); }, { immediate: true });
  // 离开创作页时立刻接手，刚提交的任务不会漏掉。
  watch(options.studioOpen, open => { if (!open) void poll(); });
  document.addEventListener("visibilitychange", refresh);
  window.addEventListener("pageshow", refresh);
  onBeforeUnmount(() => {
    stopped = true;
    clearTimeout(timer);
    document.removeEventListener("visibilitychange", refresh);
    window.removeEventListener("pageshow", refresh);
  });
  return { running };
}
