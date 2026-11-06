import { botTools, harnessTools, hostTools } from "@coda/bot";

// 工具的动作与对象：输入框上方的进度和对话里的工具行共用，三种状态的文案由它们拼出。
const toolActions: Record<string, [verb: string, object: string]> = {
  [harnessTools.list]: ["查看", "最近工程"],
  [harnessTools.open]: ["打开", "Work"],
  [harnessTools.workbench]: ["操作", "工作台"],
  [botTools.list]: ["查看", "其他 Coda"],
  [botTools.read]: ["读取", "对话"],
  [botTools.message]: ["等", "回复"],
  [botTools.copy]: ["复制", "文件"],
  [botTools.routine]: ["设置", "例行任务"],
  [hostTools.bash]: ["运行", "命令"],
  [hostTools.otherMemory]: ["读取", "其他 Agent 的记忆"],
  read: ["读取", "文件"],
  ls: ["查看", "文件"],
  write: ["写", "文件"],
  edit: ["修改", "文件"],
  downloadImage: ["下载", "图片"],
  generateImage: ["生成", "图片"],
  generateVideo: ["生成", "视频"],
  generateAudio: ["生成", "音频"],
  generateMusic: ["生成", "音乐"],
  listMediaModels: ["查看", "媒体模型"],
  web_search: ["搜索", "网页"],
  web_fetch: ["读取", "网页"],
  memory: ["查看", "记忆"],
  loadTools: ["加载", "工具"],
  skillOperator: ["管理", "技能"],
  assetOperator: ["管理", "素材库"],
  ffmpeg: ["处理", "音视频"],
  ffprobe: ["查看", "媒体信息"],
  browser: ["操作", "浏览器"],
  getMusicStatus: ["查询", "音乐任务"],
  stopMusic: ["停止", "音乐任务"],
  recoverMusic: ["恢复", "音乐任务"],
  listMusicWorks: ["查看", "音乐作品"],
  getMusicConnection: ["查看", "音乐服务连接"],
  resolveMusicBilibili: ["解析", "B 站音乐"],
  extractMusicBilibili: ["提取", "B 站音乐"],
  createMusicUpload: ["创建", "音乐来源"],
  sendMusicUpload: ["上传", "音乐来源"],
  getMusicUpload: ["查看", "音乐来源"],
  removeMusicUpload: ["删除", "音乐来源"],
};

export function toolLabel(name: string, state: "running" | "done" | "failed") {
  const [verb, object] = toolActions[name] ?? ["调用", ` ${name}`];
  return { running: `正在${verb}${object}`, done: `${verb}了${object}`, failed: `没能${verb}${object}` }[state];
}
