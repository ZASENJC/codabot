import { botTools, harnessTools, hostTools, scienceTools, vpsTools, workspaceTools } from "@coda/bot";
import { getMusicOperationMeta } from "@coda/music";

// 工具的动作与对象：输入框上方的进度和对话里的工具行共用，三种状态的文案由它们拼出。
const toolActions: Record<string, [verb: string, object: string]> = {
  harnessProject: ["查看", "Harness 工程"],
  news: ["查阅", "Coda News"],
  localKernel: ["使用", "本机内核"],
  [harnessTools.list]: ["查看", "最近工程"],
  [harnessTools.open]: ["打开", "Work"],
  [harnessTools.workbench]: ["操作", "工作台"],
  docInspect: ["检查", "文档结构"],
  docRead: ["读取", "文档内容"],
  docRender: ["渲染", "文档页面"],
  docEdit: ["编辑", "文档"],
  docCreate: ["新建", "文档"],
  docProposeChanges: ["写入", "文档修订建议"],
  [scienceTools.literatureSearch]: ["检索", "学术文献"],
  [scienceTools.literatureFeed]: ["拉取", "文献订阅"],
  [scienceTools.zoteroLibrary]: ["读取", "Zotero 文献库"],
  [scienceTools.listScienceProjects]: ["查看", "论文工作区"],
  [scienceTools.createScienceProject]: ["新建", "论文工作区"],
  [scienceTools.scienceKnowledge]: ["操作", "文献知识库"],
  [scienceTools.scienceManuscript]: ["处理", "论文文稿"],
  [scienceTools.runScienceFigure]: ["运行", "科研绘图脚本"],
  [scienceTools.scienceOcrWorkflow]: ["运行", "OCR 与审校工作流"],
  [scienceTools.openInScience]: ["打开", "Science"],
  [workspaceTools.list]: ["查看", "协作空间"],
  [workspaceTools.overview]: ["查看", "协作空间概览"],
  [workspaceTools.search]: ["检索", "协作空间"],
  [workspaceTools.docList]: ["列出", "协作空间文档"],
  [workspaceTools.docRead]: ["读取", "协作空间文档"],
  [workspaceTools.docRevisions]: ["查看", "文档历史版本"],
  [workspaceTools.kbSearch]: ["检索", "运维知识库"],
  [workspaceTools.kbProposals]: ["查看", "待审提案"],
  [workspaceTools.todoList]: ["查看", "协作空间待办"],
  [workspaceTools.surveyList]: ["列出", "调研"],
  [workspaceTools.surveyRead]: ["读取", "调研表单"],
  [workspaceTools.surveySummary]: ["统计", "调研结果"],
  [workspaceTools.surveyResponses]: ["查看", "调研样本"],
  [workspaceTools.surveyExportCsv]: ["导出", "去标识调研样本"],
  [workspaceTools.attachmentRead]: ["读取", "协作空间附件"],
  [workspaceTools.memberList]: ["查看", "协作空间成员"],
  [workspaceTools.cacheSync]: ["刷新", "离线只读缓存"],
  [workspaceTools.docDraft]: ["起草", "协作空间文档"],
  [workspaceTools.docSave]: ["保存", "协作空间文档"],
  [workspaceTools.docLock]: ["设置", "文档编辑软锁"],
  [workspaceTools.docVerify]: ["核验", "协作空间文档"],
  [workspaceTools.spaceUpsert]: ["保存", "协作空间分区"],
  [workspaceTools.kbPropose]: ["提交", "知识库提案"],
  [workspaceTools.todoUpsert]: ["保存", "协作空间待办"],
  [workspaceTools.surveyUpsert]: ["保存", "调研表单"],
  [workspaceTools.surveyValidity]: ["标记", "调研样本有效性"],
  [workspaceTools.docDelete]: ["删除", "协作空间文档"],
  [workspaceTools.docRestore]: ["恢复", "文档历史版本"],
  [workspaceTools.docShare]: ["设置", "文档公开分享"],
  [workspaceTools.todoDelete]: ["删除", "协作空间待办"],
  [workspaceTools.surveyImportCsv]: ["导入", "调研样本 CSV"],
  [workspaceTools.attachmentUpload]: ["上传", "协作空间附件"],
  [workspaceTools.cfPreflight]: ["预检", "Cloudflare 部署"],
  [workspaceTools.cfDeploy]: ["部署", "Cloudflare 协作空间"],
  [workspaceTools.openInWorkspace]: ["打开", "协作空间"],
  [vpsTools.listSessions]: ["查看", "远程 VPS 会话"],
  [vpsTools.terminalOpen]: ["开启", "远端终端"],
  [vpsTools.terminalTakeover]: ["调整", "远端终端控制权"],
  [vpsTools.terminalSnapshot]: ["读取", "远端终端画面"],
  [vpsTools.terminalSend]: ["发送", "远端终端内容"],
  [vpsTools.terminalWait]: ["等待", "远端终端"],
  [vpsTools.agentTranscript]: ["读取", "远端会话记录"],
  [vpsTools.exec]: ["执行", "远端命令"],
  [vpsTools.syncStatus]: ["查看", "镜像同步状态"],
  [vpsTools.syncHandoff]: ["交接", "镜像同步"],
  [vpsTools.worktreeOpen]: ["新建", "工作树工程"],
  [vpsTools.hostConnect]: ["连接", "远程主机"],
  [vpsTools.filesList]: ["列出", "远端目录"],
  [vpsTools.fileRead]: ["读取", "远端文件"],
  [vpsTools.filesTransfer]: ["传输", "远端文件"],
  [vpsTools.filesMkdir]: ["新建", "远端文件夹"],
  [vpsTools.filesDelete]: ["删除", "远端文件"],
  [vpsTools.portsList]: ["查看", "远端监听端口"],
  [vpsTools.portForward]: ["调整", "端口转发"],
  [vpsTools.gitReview]: ["审阅", "远端 Git 改动"],
  [vpsTools.syncDetail]: ["查看", "同步面板明细"],
  [vpsTools.syncControl]: ["控制", "镜像同步"],
  [vpsTools.syncResolve]: ["处理", "同步冲突"],
  [vpsTools.worktreeArchive]: ["归档", "工作树工程"],
  [botTools.list]: ["查看", "其他 Coda"],
  [botTools.read]: ["读取", "对话"],
  [botTools.message]: ["等", "回复"],
  [botTools.replyInGroup]: ["中途回复", "群消息"],
  [botTools.interruptGroupMember]: ["打断并重定向", "群成员"],
  [botTools.copy]: ["复制", "文件"],
  [botTools.routine]: ["设置", "例行任务"],
  [botTools.plugins]: ["配置", "绑定插件"],
  [botTools.persona]: ["设置", "角色人设"],
  [botTools.avatar]: ["更换", "角色头像"],
  [botTools.workspace]: ["绑定", "工作区"],
  [botTools.groupMembers]: ["管理", "群聊成员"],
  [botTools.plan]: ["更新", "任务规划"],
  updateGoal: ["更新", "会话目标"],
  [hostTools.bash]: ["运行", "命令"],
  bashOutput: ["查看", "后台输出"],
  bashStop: ["停止", "后台服务"],
  subAgent: ["调用", "子代理"],
  [hostTools.otherMemory]: ["读取", "其他 Agent 的记忆"],
  [hostTools.listAppOperations]: ["查看", "应用操作"],
  [hostTools.appOperation]: ["执行", "应用操作"],
  read: ["读取", "文件"],
  ls: ["查看", "文件"],
  grep: ["搜索", "代码"],
  find: ["查找", "文件"],
  glob: ["查找", "文件"],
  write: ["写", "文件"],
  edit: ["修改", "文件"],
  workspaceFiles: ["操作", "工作区文件"],
  getDocument: ["读取", "当前文档"],
  openDocument: ["打开", "文档"],
  writeDocument: ["保存", "当前文档"],
  switchPanel: ["切换", "面板"],
  downloadImage: ["下载", "图片"],
  generateImage: ["生成", "图片"],
  generateVideo: ["生成", "视频"],
  generateAudio: ["生成", "音频"],
  generateMusic: ["生成", "音乐"],
  listMediaModels: ["查看", "媒体模型"],
  getMediaStatus: ["查询", "媒体任务"],
  web_search: ["搜索", "网页"],
  web_fetch: ["读取", "网页"],
  memory: ["查看", "记忆"],
  loadTools: ["加载", "工具"],
  skillOperator: ["管理", "技能"],
  pluginBuilder: ["构建", "插件"],
  ffmpeg: ["处理", "音视频"],
  ffprobe: ["查看", "媒体信息"],
  transcribeAudio: ["转写", "音频"],
  browser: ["操作", "浏览器"],
  runTeam: ["调用", "团队"],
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
  fishPet: ["互动", "大肥鱼桌宠"],
  biliEyes: ["刷", "B 站"],
  mailbox: ["查看", "邮箱"],
  qqOfficial: ["操作", "QQ 官方机器人"],
};

export function toolActionFromArgs(name: string, args: unknown): string | undefined {
  if (!args || typeof args !== "object") return undefined;
  const record = args as { action?: unknown; input?: unknown };
  if (name === "generateMusic" && record.input && typeof record.input === "object") {
    const op = (record.input as { op?: unknown }).op;
    if (typeof op === "string" && op) return op;
  }
  return typeof record.action === "string" && record.action ? record.action : undefined;
}

const scienceActionLabels: Record<string, Record<string, [string, string]>> = {
  [scienceTools.scienceKnowledge]: {
    search: ["检索", "文献知识库"],
    read: ["精读", "文献笔记"],
    list: ["浏览", "工作区目录"],
    saveCard: ["保存", "研究知识卡"],
    importPaper: ["导入", "学术文献"],
  },
  [scienceTools.scienceManuscript]: {
    read: ["读取", "论文文稿"],
    listSuggestions: ["查看", "文稿修改建议"],
    proposeEdit: ["提交", "文稿修改建议"],
    create: ["新建", "论文文稿"],
  },
  [scienceTools.zoteroLibrary]: {
    status: ["检测", "Zotero 文献库"],
    collections: ["查看", "Zotero 分类"],
    search: ["搜索", "Zotero 文献库"],
  },
  [scienceTools.literatureFeed]: {
    listSubscriptions: ["查看", "文献订阅源"],
    fetch: ["拉取", "文献订阅更新"],
  },
  [scienceTools.runScienceFigure]: {
    inspect: ["查看", "科研图表版本"],
    rollback: ["回滚", "科研图表版本"],
    list: ["查看", "科研图表列表"],
    run: ["运行", "科研绘图脚本"],
  },
  [scienceTools.scienceOcrWorkflow]: {
    status: ["检测", "系统 OCR 能力"],
    list: ["查看", "OCR 审校记录"],
    read: ["读取", "OCR 审校详情"],
    run: ["运行", "OCR 与三审三校工作流"],
    export: ["导出", "OCR 审校定稿"],
  },
};

export function toolLabel(name: string, state: "running" | "done" | "failed", action?: string) {
  if (name === "generateMusic") {
    const meta = getMusicOperationMeta(action);
    if (meta) {
      return { running: `正在${meta.label}`, done: `完成了${meta.label}`, failed: `没能完成${meta.label}` }[state];
    }
  }
  const sciencePair = action ? scienceActionLabels[name]?.[action] : undefined;
  if (sciencePair) {
    const [verb, object] = sciencePair;
    return { running: `正在${verb}${object}`, done: `${verb}了${object}`, failed: `没能${verb}${object}` }[state];
  }
  if (name === botTools.plugins) {
    if (action === "list") return { running: "正在查看绑定插件", done: "查看了绑定插件", failed: "没能查看绑定插件" }[state];
    if (action === "reset") return { running: "正在恢复全部插件", done: "已恢复全部插件", failed: "没能恢复全部插件" }[state];
    if (action === "unbind") return { running: "正在解绑插件", done: "已解绑插件", failed: "没能解绑插件" }[state];
    return { running: "正在配置绑定插件", done: "已更新绑定插件", failed: "没能配置绑定插件" }[state];
  }
  if (name === botTools.persona) {
    if (action === "get") return { running: "正在查看角色人设", done: "查看了角色人设", failed: "没能查看角色人设" }[state];
    if (action === "import") return { running: "正在导入角色卡", done: "已导入角色卡", failed: "没能导入角色卡" }[state];
    if (action === "reset") return { running: "正在恢复默认人设", done: "已恢复默认人设", failed: "没能恢复默认人设" }[state];
    return { running: "正在设置角色人设", done: "已更新角色人设", failed: "没能设置角色人设" }[state];
  }
  if (name === botTools.avatar) {
    if (action === "get") return { running: "正在查看角色头像", done: "查看了角色头像", failed: "没能查看角色头像" }[state];
    if (action === "reset") return { running: "正在恢复默认头像", done: "已恢复默认头像", failed: "没能恢复默认头像" }[state];
    return { running: "正在更换角色头像", done: "已更换角色头像", failed: "没能更换角色头像" }[state];
  }
  if (name === botTools.workspace) {
    if (action === "get") return { running: "正在查看工作区", done: "查看了工作区", failed: "没能查看工作区" }[state];
    if (action === "reset") return { running: "正在解绑工作区", done: "已解绑工作区", failed: "没能解绑工作区" }[state];
    return { running: "正在绑定工作区", done: "已绑定工作区", failed: "没能绑定工作区" }[state];
  }
  if (name === botTools.groupMembers) {
    if (action === "list") return { running: "正在查看群聊成员", done: "查看了群聊成员", failed: "没能查看群聊成员" }[state];
    return { running: "正在新增群聊成员", done: "已新增群聊成员", failed: "没能新增群聊成员" }[state];
  }
  if (name === "pluginBuilder") {
    if (action === "inspect") return { running: "正在查看插件信息", done: "查看了插件信息", failed: "没能查看插件信息" }[state];
    if (action === "install") return { running: "正在安装插件", done: "已安装插件", failed: "没能安装插件" }[state];
    return { running: "正在构建插件", done: "已构建插件", failed: "没能构建插件" }[state];
  }
  const [verb, object] = toolActions[name] ?? (name.startsWith("mcp_") ? ["调用", "外部 MCP 工具"] : ["调用", ` ${name}`]);
  return { running: `正在${verb}${object}`, done: `${verb}了${object}`, failed: `没能${verb}${object}` }[state];
}

// 匹配终端输出中的 ANSI 颜色与光标控制序列（ESC = \x1b）。
// eslint-disable-next-line no-control-regex
const ansiPattern = /\x1b\[[0-9;?]*[ -/]*[@-~]/g;

// 从流式输出的终端文本中提取最新一行有效进度（去掉 ANSI 控制符与回车覆盖帧）。
export function latestToolOutputLine(output: unknown, maxLength = 80): string {
  if (typeof output !== "string" || !output) return "";
  const lines = output.replace(ansiPattern, "").split(/[\r\n]+/).map(line => line.trim()).filter(Boolean);
  const last = lines.at(-1) ?? "";
  return last.length > maxLength ? `${last.slice(0, maxLength)}…` : last;
}

export function formatElapsed(seconds: number): string {
  if (seconds < 60) return `${seconds}秒`;
  const minutes = Math.floor(seconds / 60);
  const remainSeconds = seconds % 60;
  if (minutes < 60) return remainSeconds ? `${minutes}分${String(remainSeconds).padStart(2, "0")}秒` : `${minutes}分`;
  const hours = Math.floor(minutes / 60);
  const remainMinutes = minutes % 60;
  return `${hours}时${String(remainMinutes).padStart(2, "0")}分`;
}
