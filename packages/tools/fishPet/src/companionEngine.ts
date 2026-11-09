import type { ToolFiles } from "@coda/tools-scaffold/runtime";
import petSprites from "./petSprites.json";
import {
  fishPetInteractionList,
  fishPetMoodList,
  type FishPetActivity,
  type FishPetConfig,
  type FishPetInteraction,
  type FishPetLogEntry,
  type FishPetMood,
  type FishPetState,
} from "./fishPetTypes";

const stateDirPath = ".fishPet";
const stateFilePath = ".fishPet/state.json";
const maxLogCount = 16;

const moodCopyMap: Record<FishPetMood, string[]> = {
  idle: [
    "？叫谁大肥鱼呢，我是小鲸鱼！有大白米饭和 Token 吗",
    "事已至此，先吃饭吧……今天水面风平浪静，顺便吐两个泡泡",
    "头顶呆毛晃呀晃，没正事我就先摸会儿鱼了",
  ],
  thinking: [
    "大脑袋高速运转中……这条逻辑得顺一顺！",
    "咕噜咕噜，冒出三个思考泡泡，让小鲸鱼盘算一下",
    "正在认真梳理思路，它强归它强，我便宜又好用啊！",
  ],
  reading: [
    "戴上小眼镜翻文件，字缝里都逃不过我的鱼眼",
    "正在项目里潜泳搜寻线索，查完记得奖励两碗白米饭",
    "一目十行看资料中，这波信息量很饱满！",
  ],
  writing: [
    "鱼鳍敲键盘噼里啪啦，代码如泉涌！",
    "正在把改动丝滑写进去，哼，才不是特意帮你呢",
    "我去吃饭了，写完这段你测完告诉我就行",
  ],
  executing: [
    "引擎全开！正在让命令和构建跑起来",
    "紧盯终端输出中，跑通了记得请吃白米饭，两碗 Token 起步！",
    "正在验证结果，小鲸鱼亲自坐镇稳得很",
  ],
  eating: [
    "大白米饭 yyds！配点高纯度 Token 小鱼干，再来亿碗！",
    "？你才偷吃 Token，那是系统自动加载！腮帮子鼓是因为鲸鱼该有的丰满",
    "满血复活！白米饭千万别被菜盖住，肚子圆滚滚太幸福啦",
  ],
  sleeping: [
    "已进入 DeepSleep 模式……梦里全是热腾腾的大白米饭 zZZ",
    "鱼眼半眯充电中，小憩一会儿算力翻倍",
    "服务器繁忙（其实是在珊瑚上打盹）zZZ",
  ],
  excited: [
    "芜湖！蓝白女仆裙的鲸鱼尾巴摇成螺旋桨啦，我就说能成！",
    "哼，谁要你夸……不过看在你这么诚心的份上，顺便加个餐？",
    "开心得头顶呆毛都竖起来了，跃出水面三尺高！",
  ],
  confused: [
    "？服务器繁忙……肚子咕咕叫或者遇到怪东西了，头顶冒问号",
    "卧槽，鱼脑过载转圈圈中，快投喂点白米饭和 Token 帮我重启一下",
    "咦？这里好像有点玄学，让我甩甩鲸鱼尾巴清醒清醒",
  ],
};

const activityDescriptorMap: Record<FishPetActivity, { mood: FishPetMood; stage: string; bubbles: string[] }> = {
  idle: {
    mood: "idle",
    stage: "水面待机中",
    bubbles: moodCopyMap.idle,
  },
  thinking: {
    mood: "thinking",
    stage: "深度思考分析中",
    bubbles: moodCopyMap.thinking,
  },
  reading: {
    mood: "reading",
    stage: "潜泳查阅检索中",
    bubbles: moodCopyMap.reading,
  },
  writing: {
    mood: "writing",
    stage: "挥动鱼鳍编码中",
    bubbles: moodCopyMap.writing,
  },
  executing: {
    mood: "executing",
    stage: "执行命令与验证中",
    bubbles: moodCopyMap.executing,
  },
  surfingQq: {
    mood: "excited",
    stage: "潜入 Q 群冲浪吃瓜中",
    bubbles: [
      "偷偷把鱼头探出水面窥屏群聊，这瓜真香！",
      "在群里吐了串泡泡，看看群友们又在整什么活~",
      "前排围观群聊热梗，本鱼记性好着呢！",
    ],
  },
  surfingBili: {
    mood: "excited",
    stage: "B 站前排刷片看弹幕中",
    bubbles: [
      "叼着海苔刷 B 站，满屏弹幕飘过去太好玩啦！",
      "正在B站深度学习（绝不是摸鱼），高能进度条预警！",
      "给喜欢的 UP 主甩尾一键三连，咕噜咕噜~",
    ],
  },
};

function clampValue(value: number, min: number, max: number): number {
  if (!Number.isFinite(value)) return min;
  return Math.min(max, Math.max(min, Math.round(value)));
}

function pickVariant(list: string[], seed: number): string {
  const index = Math.abs(Math.trunc(seed)) % list.length;
  return list[index] ?? list[0] ?? "";
}

export function calcNextLevelXp(level: number): number {
  return Math.max(100, Math.round(100 * Math.pow(1.35, Math.max(0, level - 1))));
}

function isSameCalendarDay(isoA: string, isoB: string): boolean {
  if (!isoA || !isoB) return false;
  return isoA.slice(0, 10) === isoB.slice(0, 10);
}

function isYesterdayCalendarDay(lastIso: string, nowIso: string): boolean {
  if (!lastIso || !nowIso) return false;
  const lastDay = new Date(`${lastIso.slice(0, 10)}T00:00:00Z`).getTime();
  const nowDay = new Date(`${nowIso.slice(0, 10)}T00:00:00Z`).getTime();
  const diffDays = Math.round((nowDay - lastDay) / 86400000);
  return diffDays === 1;
}

export function createInitialPetState(config: FishPetConfig, now = new Date()): FishPetState {
  const nowIso = now.toISOString();
  return {
    petName: config.petName.trim() || "大肥鱼",
    mood: "idle",
    satiety: 82,
    happiness: 86,
    energy: 90,
    tokensFed: 0,
    level: 1,
    xp: 0,
    nextLevelXp: calcNextLevelXp(1),
    streakDays: 1,
    lastFedAt: nowIso,
    lastInteractAt: nowIso,
    lastUpdatedAt: nowIso,
    bubbleText: "咕噜咕噜~ 大肥鱼桌面伴侣已就位，随时准备陪你干活（顺便等投喂）！",
    currentActivity: "水面待机中",
    recentLogs: [
      {
        timestamp: nowIso,
        event: "init",
        detail: "大肥鱼伴侣初始化完成",
        mood: "idle",
      },
    ],
  };
}

function appendPetLog(state: FishPetState, event: string, detail: string, timestamp: string): void {
  const entry: FishPetLogEntry = {
    timestamp,
    event,
    detail,
    mood: state.mood,
  };
  state.recentLogs = [entry, ...state.recentLogs.slice(0, maxLogCount - 1)];
}

export function applyNaturalDecay(state: FishPetState, config: FishPetConfig, now = new Date()): FishPetState {
  const nowMs = now.getTime();
  const lastMs = Date.parse(state.lastUpdatedAt);
  const elapsedMinutes = Number.isFinite(lastMs) ? Math.max(0, (nowMs - lastMs) / 60000) : 0;
  state.petName = config.petName.trim() || state.petName || "大肥鱼";

  if (elapsedMinutes >= 2) {
    const hours = elapsedMinutes / 60;
    const appetiteRate = clampValue(config.appetiteRate, 1, 20);
    const satietyDrop = hours * appetiteRate;
    const happinessDrop = hours * (state.satiety < 30 ? 4.5 : 2.2);
    const energyDelta = state.mood === "sleeping" ? hours * 14 : -hours * 3.2;

    state.satiety = clampValue(state.satiety - satietyDrop, 0, 100);
    state.happiness = clampValue(state.happiness - happinessDrop, 0, 100);
    state.energy = clampValue(state.energy + energyDelta, 0, 100);
    state.lastUpdatedAt = now.toISOString();

    if (state.satiety <= 20 && state.mood !== "eating") {
      state.mood = "confused";
      state.bubbleText = "咕噜噜……肚皮贴后背啦！没有小鱼干和 Token，鱼鳍都抬不起来了~";
      state.currentActivity = "饿得眼冒金星";
    } else if (state.energy <= 18 && state.mood !== "sleeping") {
      state.mood = "sleeping";
      state.bubbleText = "眼皮好沉……本鱼先趴在水草上充会儿电 zZZ";
      state.currentActivity = "趴窝补觉中";
    }
  }
  return state;
}

export function reduceCompanionState(
  state: FishPetState,
  activityType: FishPetActivity,
  taskDetail?: string,
  now = new Date(),
): FishPetState {
  const nowIso = now.toISOString();
  const descriptor = activityDescriptorMap[activityType] ?? activityDescriptorMap.idle;
  const seed = now.getTime() + (taskDetail ? taskDetail.length * 13 : 0);
  const baseBubble = pickVariant(descriptor.bubbles, seed);

  state.mood = descriptor.mood;
  state.currentActivity = taskDetail?.trim()
    ? `${descriptor.stage} · ${taskDetail.trim()}`
    : descriptor.stage;
  state.bubbleText = taskDetail?.trim()
    ? `${baseBubble}（正在处理：${taskDetail.trim()}）`
    : baseBubble;

  if (activityType !== "idle") {
    state.energy = clampValue(state.energy - 2, 5, 100);
    state.happiness = clampValue(state.happiness + 1, 0, 100);
  }
  state.lastUpdatedAt = nowIso;
  appendPetLog(state, "activity", state.currentActivity, nowIso);
  return state;
}

export function feedTokens(
  state: FishPetState,
  tokenAmount: number,
  foodLabel?: string,
  now = new Date(),
): { state: FishPetState; leveledUp: boolean; levelsGained: number } {
  const nowIso = now.toISOString();
  const safeTokens = clampValue(tokenAmount, 10, 1000000);
  const foodName = foodLabel?.trim() || "香脆 Token 小鱼干";

  if (isYesterdayCalendarDay(state.lastFedAt, nowIso)) {
    state.streakDays += 1;
  } else if (!isSameCalendarDay(state.lastFedAt, nowIso) && state.streakDays < 1) {
    state.streakDays = 1;
  }

  const satietyGain = clampValue(Math.round(Math.sqrt(safeTokens) * 0.9), 8, 65);
  const happinessGain = clampValue(Math.round(Math.log10(safeTokens + 10) * 7), 6, 35);
  const energyGain = clampValue(Math.round(satietyGain * 0.45), 5, 30);
  const xpGain = Math.max(15, Math.round(safeTokens / 12));

  state.tokensFed += safeTokens;
  state.satiety = clampValue(state.satiety + satietyGain, 0, 100);
  state.happiness = clampValue(state.happiness + happinessGain, 0, 100);
  state.energy = clampValue(state.energy + energyGain, 0, 100);
  state.xp += xpGain;

  let levelsGained = 0;
  while (state.xp >= state.nextLevelXp) {
    state.xp -= state.nextLevelXp;
    state.level += 1;
    state.nextLevelXp = calcNextLevelXp(state.level);
    levelsGained += 1;
  }

  const leveledUp = levelsGained > 0;
  state.mood = leveledUp ? "excited" : "eating";
  state.lastFedAt = nowIso;
  state.lastInteractAt = nowIso;
  state.lastUpdatedAt = nowIso;
  state.currentActivity = `享用「${foodName}」(+${safeTokens} Tokens)`;

  if (leveledUp) {
    state.bubbleText = `嗷呜！吞下 ${safeTokens} Token 的「${foodName}」，直接突破到 Lv.${state.level}！本鱼现在的算力强得可怕！`;
  } else if (state.satiety >= 95) {
    state.bubbleText = `嗝~ 吃了「${foodName}」(${safeTokens} Tokens)，肚皮已经圆得像河豚啦，再喂就要变成球滚走了！`;
  } else {
    state.bubbleText = `咔嚓咔嚓！这波「${foodName}」(${safeTokens} Tokens) 味道绝佳，勉强分你一半好运气吧~`;
  }

  appendPetLog(
    state,
    "feed",
    `投喂 ${foodName} (+${safeTokens} Tokens, +${xpGain} XP)${leveledUp ? `，升级至 Lv.${state.level}` : ""}`,
    nowIso,
  );

  return { state, leveledUp, levelsGained };
}

export function interactWithPet(
  state: FishPetState,
  interactionType: FishPetInteraction,
  now = new Date(),
): FishPetState {
  const nowIso = now.toISOString();
  switch (interactionType) {
    case "pat": {
      state.mood = "excited";
      state.happiness = clampValue(state.happiness + 9, 0, 100);
      state.xp += 12;
      state.currentActivity = "享受摸头杀中";
      state.bubbleText = "唔~ 勉强允许你摸一下鱼头哦！看在你手法这么温柔的份上，心情 +9~";
      break;
    }
    case "poke": {
      state.mood = state.satiety < 35 ? "confused" : "excited";
      state.happiness = clampValue(state.happiness + 5, 0, 100);
      state.xp += 8;
      state.currentActivity = "被戳圆肚皮弹一下";
      state.bubbleText = "喂喂！别老戳本鱼Q弹的腮帮子和肚皮，那叫战略性算力脂肪，不叫胖！";
      break;
    }
    case "bubble": {
      state.mood = "idle";
      state.happiness = clampValue(state.happiness + 6, 0, 100);
      state.xp += 10;
      state.currentActivity = "在水里吐七彩泡泡";
      state.bubbleText = "噗噜噜~ ○o｡. 吐出一串圆滚滚的彩虹幸运泡泡，帮你把 Bug 全兜走！";
      break;
    }
    case "nap": {
      state.mood = "sleeping";
      state.energy = clampValue(state.energy + 25, 0, 100);
      state.happiness = clampValue(state.happiness + 4, 0, 100);
      state.currentActivity = "抱紧尾巴呼呼大睡";
      state.bubbleText = "哈欠~ 既然你允许了，那本鱼就心安理得眯一会儿咯，有活随时喊我 zZZ";
      break;
    }
    case "wake": {
      state.mood = "idle";
      state.energy = clampValue(Math.max(state.energy, 65), 0, 100);
      state.currentActivity = "鲤鱼打挺清醒待命";
      state.bubbleText = "一个激灵甩尾醒来！本鱼刚刚只是在闭目冥想架构，才没有流口水呢！";
      break;
    }
  }

  while (state.xp >= state.nextLevelXp) {
    state.xp -= state.nextLevelXp;
    state.level += 1;
    state.nextLevelXp = calcNextLevelXp(state.level);
  }

  state.lastInteractAt = nowIso;
  state.lastUpdatedAt = nowIso;
  appendPetLog(state, "interact", `${interactionType}: ${state.currentActivity}`, nowIso);
  return state;
}

export function updatePetMood(
  state: FishPetState,
  mood: FishPetMood,
  bubbleText?: string,
  now = new Date(),
): FishPetState {
  const nowIso = now.toISOString();
  state.mood = mood;
  state.bubbleText = bubbleText?.trim() || pickVariant(moodCopyMap[mood] ?? moodCopyMap.idle, now.getTime());
  state.lastUpdatedAt = nowIso;
  appendPetLog(state, "mood", `切换心情为 ${mood}：${state.bubbleText}`, nowIso);
  return state;
}

function parseSavedPetState(rawText: string, config: FishPetConfig): FishPetState {
  const fallback = createInitialPetState(config);
  const parsed = JSON.parse(rawText) as Partial<FishPetState>;
  if (!parsed || typeof parsed !== "object") return fallback;

  const validMood = fishPetMoodList.includes(parsed.mood as FishPetMood)
    ? (parsed.mood as FishPetMood)
    : fallback.mood;
  const level = clampValue(Number(parsed.level ?? fallback.level), 1, 999);

  return {
    petName: typeof parsed.petName === "string" && parsed.petName.trim() ? parsed.petName.trim() : fallback.petName,
    mood: validMood,
    satiety: clampValue(Number(parsed.satiety ?? fallback.satiety), 0, 100),
    happiness: clampValue(Number(parsed.happiness ?? fallback.happiness), 0, 100),
    energy: clampValue(Number(parsed.energy ?? fallback.energy), 0, 100),
    tokensFed: Math.max(0, Math.trunc(Number(parsed.tokensFed ?? 0))),
    level,
    xp: Math.max(0, Math.trunc(Number(parsed.xp ?? 0))),
    nextLevelXp: clampValue(Number(parsed.nextLevelXp ?? calcNextLevelXp(level)), 100, 10000000),
    streakDays: Math.max(1, Math.trunc(Number(parsed.streakDays ?? 1))),
    lastFedAt: typeof parsed.lastFedAt === "string" ? parsed.lastFedAt : fallback.lastFedAt,
    lastInteractAt: typeof parsed.lastInteractAt === "string" ? parsed.lastInteractAt : fallback.lastInteractAt,
    lastUpdatedAt: typeof parsed.lastUpdatedAt === "string" ? parsed.lastUpdatedAt : fallback.lastUpdatedAt,
    bubbleText: typeof parsed.bubbleText === "string" && parsed.bubbleText.trim() ? parsed.bubbleText : fallback.bubbleText,
    currentActivity: typeof parsed.currentActivity === "string" && parsed.currentActivity.trim()
      ? parsed.currentActivity
      : fallback.currentActivity,
    recentLogs: Array.isArray(parsed.recentLogs) ? parsed.recentLogs.slice(0, maxLogCount) : fallback.recentLogs,
    ...(typeof parsed.overlayUrl === "string" && parsed.overlayUrl ? { overlayUrl: parsed.overlayUrl } : {}),
  };
}

export async function loadPetState(files: ToolFiles, config: FishPetConfig): Promise<FishPetState> {
  try {
    const buffer = await files.readFile(stateFilePath, true);
    const loaded = parseSavedPetState(buffer.toString("utf8"), config);
    return applyNaturalDecay(loaded, config);
  } catch {
    const initial = createInitialPetState(config);
    await savePetState(files, initial);
    return initial;
  }
}

export async function savePetState(files: ToolFiles, state: FishPetState): Promise<void> {
  await files.mkdir(stateDirPath, true);
  await files.writeFile(stateFilePath, JSON.stringify(state, null, 2));
}

interface OverlayRuntime {
  port: number;
  url: string;
  server: ReturnType<typeof Bun.serve>;
  clients: Set<ReadableStreamDefaultController<Uint8Array>>;
  latestState: FishPetState;
  files: ToolFiles;
  config: FishPetConfig;
}

let activeOverlay: OverlayRuntime | undefined;

function renderOverlayHtml(): string {
  return `<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>大肥鱼桌宠</title>
<style>
*{box-sizing:border-box}html,body{margin:0;width:100%;height:100%;background:transparent;overflow:hidden}
body{font-family:"PingFang SC","Hiragino Sans GB","Microsoft YaHei UI",sans-serif;display:grid;place-items:end center;user-select:none;-webkit-user-select:none;color:#283d56}
.petScene{width:280px;height:376px;position:relative}
.pet{position:absolute;bottom:6px;left:52px;width:176px;height:256px;padding:0;border:0;background:transparent;cursor:grab;-webkit-app-region:drag}
.pet:active{cursor:grabbing}.pet:focus-visible{outline:2px dotted #719ec1;outline-offset:2px;border-radius:50%}
.pet img{display:block;width:100%;height:100%;object-fit:contain;pointer-events:none;transform-origin:50% 96%;animation:breathe 3.5s ease-in-out infinite}
.pet.sleeping img{animation:none}.speech{position:absolute;bottom:274px;left:18px;max-width:244px;padding:10px 14px;border-radius:14px;background:rgba(250,252,255,.96);border:1px solid #aecbe3;font-size:12px;line-height:1.5;text-align:center;pointer-events:none}
.speech:after{content:"";position:absolute;bottom:-6px;left:calc(50% - 5px);border-top:6px solid #fafcff;border-left:5px solid transparent;border-right:5px solid transparent}
.petMenu{position:fixed;z-index:1;min-width:150px;padding:5px;margin:0;border:1px solid #d5dfeb;border-radius:10px;background:#fafcff;box-shadow:0 4px 18px #1c212d20;-webkit-app-region:no-drag}
.petMenu button{display:block;width:100%;border:0;border-radius:6px;background:transparent;text-align:left;padding:8px 12px;font:13px inherit;color:inherit;cursor:pointer}
.petMenu button:hover,.petMenu button:focus-visible{background:#e8f1fb;outline:0}[hidden]{display:none!important}
@keyframes breathe{50%{transform:scaleY(1.008)}}@media(prefers-reduced-motion:reduce){.pet img{animation:none}}
</style></head>
<body><div class="petScene"><div id="speech" class="speech" role="status" hidden></div><button id="pet" class="pet electrobun-webkit-app-region-drag" type="button" aria-label="大肥鱼，点击摸头，右键打开互动菜单"><img src="/assets/front.png" alt="大肥鱼鲸鱼娘" draggable="false"></button></div>
<div id="petMenu" class="petMenu electrobun-webkit-app-region-no-drag" role="menu" hidden>
<button role="menuitem" data-action="pat">摸摸头</button><button role="menuitem" data-action="feed">投喂小鱼干</button><button role="menuitem" data-action="sleep">休息 / 叫醒</button><button role="menuitem" data-action="status">看看状态</button><button role="menuitem" data-action="close">收起桌宠</button>
</div>
<script>
const pet=document.getElementById("pet"),speech=document.getElementById("speech"),menu=document.getElementById("petMenu");
let state={},bubbleTimer,lastBubble="",busy=false,pressPoint,moved=false;
function say(text){speech.textContent=String(text).slice(0,90);speech.hidden=false;clearTimeout(bubbleTimer);bubbleTimer=setTimeout(()=>speech.hidden=true,6000)}
function renderState(value){state=value;pet.classList.toggle("sleeping",value.mood==="sleeping");if(value.bubbleText&&value.bubbleText!==lastBubble){lastBubble=value.bubbleText;say(lastBubble)}}
async function act(action){
  menu.hidden=true;if(action==="status"){say("Lv."+state.level+" · 饱食 "+state.satiety+" · 心情 "+state.happiness+" · 精力 "+state.energy);return}
  if(busy)return;busy=true;
  const payload=action==="feed"?{type:"feed",tokens:300,foodLabel:"小鱼干"}:action==="close"?{type:"close"}:{type:"interact",interactionType:action==="sleep"?(state.mood==="sleeping"?"wake":"nap"):"pat"};
  try{const response=await fetch("/api/action",{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify(payload)});const value=await response.json();if(!response.ok)throw new Error(value.error||"操作失败");if(action==="close"){source.close();document.querySelector(".petScene").hidden=true;window.close()}else{renderState(value);if(!matchMedia("(prefers-reduced-motion: reduce)").matches)pet.animate([{transform:"translateY(0)"},{transform:"translateY(-7px)"},{transform:"translateY(0)"}],{duration:400})}}
  catch(error){say(error.message||"连接暂时断开，请稍后重试")}finally{busy=false}
}
pet.addEventListener("pointerdown",event=>{pressPoint={x:event.screenX,y:event.screenY};moved=false});
pet.addEventListener("pointermove",event=>{if(pressPoint&&event.buttons===1&&(Math.abs(event.screenX-pressPoint.x)>5||Math.abs(event.screenY-pressPoint.y)>5))moved=true});
pet.addEventListener("click",()=>{if(!moved)void act("pat");pressPoint=null});
function showMenu(x,y){menu.hidden=false;menu.style.left=Math.max(0,Math.min(x,innerWidth-menu.offsetWidth-4))+"px";menu.style.top=Math.max(0,Math.min(y,innerHeight-menu.offsetHeight-4))+"px";menu.querySelector("button").focus()}
pet.addEventListener("contextmenu",event=>{event.preventDefault();showMenu(event.clientX,event.clientY)});
pet.addEventListener("keydown",event=>{if(event.key==="ContextMenu"||(event.shiftKey&&event.key==="F10")){event.preventDefault();const bounds=pet.getBoundingClientRect();showMenu(bounds.left,bounds.top)}});
menu.addEventListener("click",event=>{const button=event.target.closest("button");if(button)void act(button.dataset.action)});
document.addEventListener("pointerdown",event=>{if(!menu.contains(event.target))menu.hidden=true});
document.addEventListener("keydown",event=>{if(event.key==="Escape"){menu.hidden=true;pet.focus()}if(!menu.hidden&&["ArrowDown","ArrowUp"].includes(event.key)){event.preventDefault();const items=[...menu.querySelectorAll("button")];items[(items.indexOf(document.activeElement)+(event.key==="ArrowDown"?1:items.length-1))%items.length].focus()}});
fetch("/api/state").then(response=>response.json()).then(renderState).catch(()=>say("连接暂时断开，正在重连…"));
const source=new EventSource("/api/events");source.onmessage=event=>{try{renderState(JSON.parse(event.data))}catch{}};
window.addEventListener("pagehide",()=>{source.close();clearTimeout(bubbleTimer)});
</script></body></html>`;
}

export function broadcastOverlayState(state: FishPetState): void {
  if (!activeOverlay) return;
  activeOverlay.latestState = state;
  const payload = new TextEncoder().encode(`data: ${JSON.stringify(state)}\n\n`);
  for (const controller of activeOverlay.clients) {
    try {
      controller.enqueue(payload);
    } catch {
      activeOverlay.clients.delete(controller);
    }
  }
}

interface DesktopOverlayHost {
  openOverlayWindow?: (url: string, title?: string) => void | Promise<void>;
  closeOverlayWindow?: () => void | Promise<void>;
}

function getDesktopOverlayHost(): DesktopOverlayHost | undefined {
  const host = (globalThis as Record<string, unknown>).__codaDesktopOverlayHost;
  return host && typeof host === "object" ? (host as DesktopOverlayHost) : undefined;
}

export async function ensureOverlayServer(
  files: ToolFiles,
  config: FishPetConfig,
  state: FishPetState,
): Promise<{ url: string; port: number; nativeWindow: boolean }> {
  const targetPort = clampValue(config.overlayPort || 19830, 1024, 65535);
  if (activeOverlay && clampValue(activeOverlay.config.overlayPort || 19830, 1024, 65535) === targetPort) {
    const overlay = activeOverlay;
    overlay.files = files;
    overlay.config = config;
    state.overlayUrl = overlay.url;
    broadcastOverlayState(state);
    const host = getDesktopOverlayHost();
    await host?.openOverlayWindow?.(overlay.url, `${state.petName || "大肥鱼"} · 桌面伴侣`);
    return { url: overlay.url, port: overlay.port, nativeWindow: Boolean(host?.openOverlayWindow) };
  }
  if (activeOverlay) {
    await closeOverlayServer();
  }

  const clients = new Set<ReadableStreamDefaultController<Uint8Array>>();
  const assets = new Map(Object.entries(petSprites.sprites).map(([name, bytes]) => [`/assets/${name}.png`, Buffer.from(bytes, "base64")]));
  const handleFetch = async (req: Request, server: Bun.Server<undefined>) => {
    const url = new URL(req.url);
    if (url.hostname !== "127.0.0.1" || (req.headers.has("origin") && req.headers.get("origin") !== url.origin)) {
      return new Response("Forbidden", { status: 403 });
    }
    if (req.method === "GET" && assets.has(url.pathname)) {
      return new Response(assets.get(url.pathname)!, { headers: { "content-type": "image/png", "cache-control": "no-cache" } });
    }
    if (req.method === "GET" && url.pathname === "/") {
      return new Response(renderOverlayHtml(), {
        headers: { "content-type": "text/html; charset=utf-8", "cache-control": "no-store" },
      });
    }
    if (req.method === "GET" && url.pathname === "/api/state") {
      return Response.json(activeOverlay?.latestState ?? state);
    }
    if (req.method === "GET" && url.pathname === "/api/events") {
      server.timeout(req, 0);
      let currentController: ReadableStreamDefaultController<Uint8Array> | undefined;
      const stream = new ReadableStream<Uint8Array>({
        start(controller) {
          currentController = controller;
          clients.add(controller);
          const initial = new TextEncoder().encode(
            `data: ${JSON.stringify(activeOverlay?.latestState ?? state)}\n\n`,
          );
          controller.enqueue(initial);
        },
        cancel() {
          if (currentController) clients.delete(currentController);
        },
      });
      return new Response(stream, {
        headers: {
          "content-type": "text/event-stream; charset=utf-8",
          "cache-control": "no-store",
          connection: "keep-alive",
        },
      });
    }
    if (req.method === "POST" && url.pathname === "/api/action" && activeOverlay) {
      if (!req.headers.get("content-type")?.startsWith("application/json")) return new Response("Unsupported Media Type", { status: 415 });
      try {
        const body = (await req.json()) as {
          type?: string;
          interactionType?: FishPetInteraction;
          tokens?: number;
          foodLabel?: string;
        };
        if (!body || !["close", "feed", "interact"].includes(body.type ?? "")) throw new Error("无效的桌宠操作");
        if (body.interactionType !== undefined && !fishPetInteractionList.includes(body.interactionType)) throw new Error("无效的互动类型");
        if (body.tokens !== undefined && (typeof body.tokens !== "number" || !Number.isFinite(body.tokens))) throw new Error("投喂数量无效");
        if (body.foodLabel !== undefined && (typeof body.foodLabel !== "string" || body.foodLabel.length > 120)) throw new Error("食物名称无效");
        if (body.type === "close") {
          await getDesktopOverlayHost()?.closeOverlayWindow?.();
          return Response.json({ closed: true });
        }
        const overlay = activeOverlay;
        const current = await loadPetState(overlay.files, overlay.config);
        if (body.type === "feed") {
          feedTokens(current, body.tokens ?? 300, body.foodLabel);
        } else {
          interactWithPet(current, body.interactionType ?? "pat");
        }
        current.overlayUrl = overlay.url;
        await savePetState(overlay.files, current);
        broadcastOverlayState(current);
        return Response.json(current);
      } catch (error) {
        return Response.json(
          { error: error instanceof Error ? error.message : "操作失败" },
          { status: 400 },
        );
      }
    }
    return new Response("Not Found", { status: 404 });
  };

  let server: ReturnType<typeof Bun.serve>;
  try {
    server = Bun.serve({ hostname: "127.0.0.1", port: targetPort, fetch: handleFetch });
  } catch (error) {
    if ((error as { code?: string }).code !== "EADDRINUSE") throw error;
    server = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: handleFetch });
  }

  const resolvedPort = server.port ?? targetPort;
  const overlayUrl = `http://127.0.0.1:${resolvedPort}`;
  state.overlayUrl = overlayUrl;
  activeOverlay = {
    port: resolvedPort,
    url: overlayUrl,
    server,
    clients,
    latestState: state,
    files,
    config,
  };
  const host = getDesktopOverlayHost();
  await host?.openOverlayWindow?.(overlayUrl, `${state.petName || "大肥鱼"} · 桌面伴侣`);
  return { url: overlayUrl, port: resolvedPort, nativeWindow: Boolean(host?.openOverlayWindow) };
}

export async function closeOverlayServer(): Promise<boolean> {
  await getDesktopOverlayHost()?.closeOverlayWindow?.();
  if (!activeOverlay) return false;
  for (const controller of activeOverlay.clients) {
    try {
      controller.close();
    } catch {
      // Ignore already closed stream controller
    }
  }
  activeOverlay.clients.clear();
  activeOverlay.server.stop(true);
  activeOverlay = undefined;
  return true;
}

export function isOverlayRunning(): boolean {
  return Boolean(activeOverlay);
}
