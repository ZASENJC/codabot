export const replayReasons = {
  UNSUPPORTED_SYSTEM_HISTORY: "旧会话的系统提示分段或工具声明格式无法完整回放",
  UNSUPPORTED_HOST_PROJECTION: "旧会话含有无法回放的用户图片附件记录",
  UNSUPPORTED_IMAGE_REFERENCE: "旧会话含有当前内核无法回放的图片引用",
};

const reasons = new Map(Object.entries({
  ...replayReasons,
  unsupported_assistant_state: "旧助手消息的结束状态无法回放",
  unsupported_session_version: "当前内核不支持写入此版本的会话",
  unsupported_pi_header: "旧会话的版本或文件头无法无损转换",
  unsupported_pi_entry: "旧会话含有无法转换的条目类型",
  unsupported_pi_role: "旧会话含有无法回放的消息角色",
  unsupported_pi_block: "旧消息含有无法回放的内容块类型",
  workspace_mismatch: "会话记录的工作区与当前工作区不符",
  conflicting_v1_ids: "旧会话的条目标识与线性格式冲突",
  invalid_v1_compaction: "旧会话的压缩保留位置无效",
  invalid_compaction_ancestor: "压缩记录引用的保留位置不在祖先分支上",
  invalid_context_edit_target: "上下文编辑引用的目标无效",
  unknown_reference: "条目引用了不存在的历史记录",
  duplicate_id: "会话中的条目标识重复",
  duplicate_key: "会话数据含有重复的 JSON 字段",
  lossy_number: "会话中的数值无法精确转换",
  lossy_projection: "转换结果无法还原为原始记录",
  missing_final_newline: "会话末行缺少结束换行符",
  missing_header: "会话缺少文件头",
  resource_limit: "会话结构超出可处理范围",
  invalid_utf8: "会话含有无效的 UTF-8 编码",
  C3_INVALID_JSON: "会话含有无效的 JSON 数据",
  C3_INVALID_CONTENT: "会话正文含有无效的 Unicode 字符",
  C3_INVALID_IDENTIFIER: "会话标识含有无效的 Unicode 字符",
}));

export function readonlyReason(raw: string): string {
  const match = /^(?:line (\d+): )?([\w]+)$/.exec(raw);
  const message = reasons.get(match?.[2] ?? "") ?? "会话记录的结构不符合可无损转换的格式";
  return match?.[1] ? `第 ${match[1]} 行，${message}` : message;
}
