import { ref } from "vue";
import type { HarnessRemoteEvent, HarnessToolkitApproval } from "@coda/contracts/harnessRemote";
import { tryUseHost } from "../../host";
import { errorMessage } from "../remoteApi";
import { answerToolkitApproval } from "./toolkitApi";

// 外部授权收件箱（设计 harnessRemoteToolkitDesign §4）：外部来源（agy 会话、对外 MCP 授权）的主人授权卡只在这里作答。
// 卡片随远程事件流到达；新开的事件流在 hello 后由后端补发全部待批，所以 hello 时先清空。
const approvals = ref<HarnessToolkitApproval[]>([]);
const answering = ref<Record<string, boolean>>({});
const errors = ref<Record<string, string>>({});

function remove(approvalId: string) {
  approvals.value = approvals.value.filter(item => item.approvalId !== approvalId);
  const { [approvalId]: _busy, ...restBusy } = answering.value;
  const { [approvalId]: _error, ...restErrors } = errors.value;
  answering.value = restBusy;
  errors.value = restErrors;
}

/** 事件流入口：处理工具包事件，返回是否已消费。 */
function handleEvent(event: HarnessRemoteEvent) {
  if (event.type === "toolkit.approval") {
    if (!approvals.value.some(item => item.approvalId === event.approval.approvalId)) {
      approvals.value = [...approvals.value, event.approval].sort((a, b) => a.createdAt - b.createdAt);
      tryUseHost()?.notifyAttention?.({
        kind: "approval",
        title: "远程工具包请求授权",
        body: event.approval.title,
        dedupeKey: `remote:${event.approval.approvalId}`,
      });
    }
  } else if (event.type === "toolkit.approvalResolved") {
    remove(event.approvalId);
  } else return false;
  return true;
}

/** 新事件流建立：后端会补发当前全部待批。 */
function reset() {
  approvals.value = [];
  answering.value = {};
  errors.value = {};
}

async function answer(approvalId: string, choice: string) {
  if (answering.value[approvalId]) return;
  answering.value = { ...answering.value, [approvalId]: true };
  try {
    await answerToolkitApproval(approvalId, { choice });
    remove(approvalId);
  } catch (error) {
    answering.value = { ...answering.value, [approvalId]: false };
    errors.value = { ...errors.value, [approvalId]: errorMessage(error, "提交失败，请重试") };
  }
}

export function useToolkitStore() {
  return { approvals, answering, errors, handleEvent, reset, answer };
}
