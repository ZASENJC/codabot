import { countRunningAgentSessions } from "@/agent/runtime/sessions";
import { countActiveMediaTasks } from "@/utils/desktop/media";

// 本机后台工作数：运行中且不在等主人答卡的回复，加上正在执行的媒体任务。须在 createApp() 设置数据目录后再加载。
export function countBackgroundActivity() {
  return countRunningAgentSessions() + countActiveMediaTasks();
}
