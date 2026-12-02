//! 大肥鱼桌宠原生内置工具（`fishPet`）：
//! 完整实现桌宠状态机、自然衰减、投喂升级、傲娇台词、本地伴侣悬浮窗控制，
//! 复用 `services/companion.rs`（`CompanionWindow` 服务桥）读写 `<data>/toolData/fishPet/.fishPet/state.json`。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{BuiltinCallContext, BuiltinManageContext, BuiltinToolOutput, BuiltinToolPlugin, BuiltinToolSpec};
use crate::driver::toolResult;
use chrono::{DateTime, NaiveDate, Utc};
use coda_contracts::{
    HostFailure, HostId, HostServiceInput, HostServiceInputService, JsonValue, ToolDescriptor,
};
use coda_host::{BoxFuture, ServiceContext};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

const maxLogCount: usize = 16;

const moods: &[&str] = &[
    "idle",
    "thinking",
    "reading",
    "writing",
    "executing",
    "eating",
    "sleeping",
    "excited",
    "confused",
];

const activities: &[&str] = &[
    "idle",
    "thinking",
    "reading",
    "writing",
    "executing",
    "surfingQq",
    "surfingBili",
];

const interactions: &[&str] = &["pat", "poke", "bubble", "nap", "wake"];

const actions: &[&str] = &[
    "status",
    "feed",
    "setMood",
    "sayBubble",
    "interact",
    "activity",
    "openOverlay",
    "closeOverlay",
];

const readmeText: &str = "\
# 大肥鱼桌宠\n\n\
提供大肥鱼桌面伴侣与电子养成工具，支持工作状态联动、Token 投喂升级、摸头戳脸互动、傲娇台词气泡、对话内动态桌宠卡片以及本地透明角色桌宠悬浮窗。\n\n\
## 接口与能力\n\n\
注册单个工具 `fishPet`，按 `action` 分发操作：`status`、`feed`、`setMood`、`sayBubble`、`interact`、`activity`、`openOverlay`、`closeOverlay`。\n\n\
## 配置规则\n\n\
- `petName`：桌宠昵称（默认 `\"大肥鱼\"`，1–40 字符）。\n\
- `appetiteRate`：每小时自然消耗饱食度基准值（1–20，默认 `5`）。\n\
- `autoOverlay`：调用大肥鱼工具时自动显示透明角色桌宠（默认 `false`）。\n\
- `overlayPort`：本地轻量桌宠悬浮页监听的 `127.0.0.1` 端口号（1024–65535，默认 `19830`）。\n";

const promptText: &str = "\
Use the fishPet tool to interact with the desktop companion 大肥鱼 (Big Fat Fish), feed it Token fish snacks, or sync the current task state.\n\
- To check satiety, mood, energy, level and total Tokens fed, call action=\"status\".\n\
- When the owner feeds or rewards the pet, or celebrates finishing a big task, call action=\"feed\" with optional tokens and foodLabel.\n\
- To pat its head, poke its face, watch it blow bubbles, or put it to sleep / wake it, call action=\"interact\" (interactionType: pat/poke/bubble/nap/wake).\n\
- To change its expression or have it say a tsundere line, call action=\"setMood\" or action=\"sayBubble\".\n\
- To sync current work or browsing state, call action=\"activity\" (thinking/reading/writing/executing/idle/surfingQq/surfingBili).\n\
- To open or hide the transparent desktop pet, call action=\"openOverlay\" or action=\"closeOverlay\"; the pet is a standalone character with no persistent status panel.";

pub struct FishPetPlugin;
pub static plugin: FishPetPlugin = FishPetPlugin;

#[derive(Clone, Debug)]
struct FishPetConfig {
    petName: String,
    appetiteRate: i64,
    autoOverlay: bool,
    overlayPort: u16,
}

#[derive(Clone, Debug)]
struct FishPetLogEntry {
    timestamp: String,
    event: String,
    detail: String,
    mood: String,
}

#[derive(Clone, Debug)]
struct FishPetState {
    petName: String,
    mood: String,
    satiety: i64,
    happiness: i64,
    energy: i64,
    tokensFed: i64,
    level: i64,
    xp: i64,
    nextLevelXp: i64,
    streakDays: i64,
    lastFedAt: String,
    lastInteractAt: String,
    lastUpdatedAt: String,
    bubbleText: String,
    currentActivity: String,
    recentLogs: Vec<FishPetLogEntry>,
    overlayUrl: Option<String>,
}

struct ParsedRequest {
    action: String,
    tokens: Option<i64>,
    foodLabel: Option<String>,
    mood: Option<String>,
    bubbleText: Option<String>,
    interactionType: Option<String>,
    activityType: Option<String>,
    taskDetail: Option<String>,
}

fn fail(status: i64, code: &str, message: impl Into<String>) -> HostFailure {
    HostFailure {
        status,
        code: HostId::try_from(code).expect("static host code"),
        message: message.into(),
    }
}

fn moodBubbles(mood: &str) -> &'static [&'static str] {
    match mood {
        "thinking" => &[
            "大脑袋高速运转中……这条逻辑得顺一顺！",
            "咕噜咕噜，冒出三个思考泡泡，让小鲸鱼盘算一下",
            "正在认真梳理思路，它强归它强，我便宜又好用啊！",
        ],
        "reading" => &[
            "戴上小眼镜翻文件，字缝里都逃不过我的鱼眼",
            "正在项目里潜泳搜寻线索，查完记得奖励两碗白米饭",
            "一目十行看资料中，这波信息量很饱满！",
        ],
        "writing" => &[
            "鱼鳍敲键盘噼里啪啦，代码如泉涌！",
            "正在把改动丝滑写进去，哼，才不是特意帮你呢",
            "我去吃饭了，写完这段你测完告诉我就行",
        ],
        "executing" => &[
            "引擎全开！正在让命令和构建跑起来",
            "紧盯终端输出中，跑通了记得请吃白米饭，两碗 Token 起步！",
            "正在验证结果，小鲸鱼亲自坐镇稳得很",
        ],
        "eating" => &[
            "大白米饭 yyds！配点高纯度 Token 小鱼干，再来亿碗！",
            "？你才偷吃 Token，那是系统自动加载！腮帮子鼓是因为鲸鱼该有的丰满",
            "满血复活！白米饭千万别被菜盖住，肚子圆滚滚太幸福啦",
        ],
        "sleeping" => &[
            "已进入 DeepSleep 模式……梦里全是热腾腾的大白米饭 zZZ",
            "鱼眼半眯充电中，小憩一会儿算力翻倍",
            "服务器繁忙（其实是在珊瑚上打盹）zZZ",
        ],
        "excited" => &[
            "芜湖！蓝白女仆裙的鲸鱼尾巴摇成螺旋桨啦，我就说能成！",
            "哼，谁要你夸……不过看在你这么诚心的份上，顺便加个餐？",
            "开心得头顶呆毛都竖起来了，跃出水面三尺高！",
        ],
        "confused" => &[
            "？服务器繁忙……肚子咕咕叫或者遇到怪东西了，头顶冒问号",
            "卧槽，鱼脑过载转圈圈中，快投喂点白米饭和 Token 帮我重启一下",
            "咦？这里好像有点玄学，让我甩甩鲸鱼尾巴清醒清醒",
        ],
        _ => &[
            "？叫谁大肥鱼呢，我是小鲸鱼！有大白米饭和 Token 吗",
            "事已至此，先吃饭吧……今天水面风平浪静，顺便吐两个泡泡",
            "头顶呆毛晃呀晃，没正事我就先摸会儿鱼了",
        ],
    }
}

fn activityDescriptor(activityType: &str) -> (&'static str, &'static str, &'static [&'static str]) {
    match activityType {
        "thinking" => ("thinking", "深度思考分析中", moodBubbles("thinking")),
        "reading" => ("reading", "潜泳查阅检索中", moodBubbles("reading")),
        "writing" => ("writing", "挥动鱼鳍编码中", moodBubbles("writing")),
        "executing" => ("executing", "执行命令与验证中", moodBubbles("executing")),
        "surfingQq" => (
            "excited",
            "潜入 Q 群冲浪吃瓜中",
            &[
                "偷偷把鱼头探出水面窥屏群聊，这瓜真香！",
                "在群里吐了串泡泡，看看群友们又在整什么活~",
                "前排围观群聊热梗，本鱼记性好着呢！",
            ],
        ),
        "surfingBili" => (
            "excited",
            "B 站前排刷片看弹幕中",
            &[
                "叼着海苔刷 B 站，满屏弹幕飘过去太好玩啦！",
                "正在B站深度学习（绝不是摸鱼），高能进度条预警！",
                "给喜欢的 UP 主甩尾一键三连，咕噜咕噜~",
            ],
        ),
        _ => ("idle", "水面待机中", moodBubbles("idle")),
    }
}

fn pickVariant(list: &[&'static str], seed: i64) -> &'static str {
    if list.is_empty() {
        return "";
    }
    let idx = (seed.unsigned_abs() as usize) % list.len();
    list[idx]
}

fn clampFloat(value: f64, min: i64, max: i64) -> i64 {
    if !value.is_finite() {
        return min;
    }
    (value.round() as i64).clamp(min, max)
}

fn calcNextLevelXp(level: i64) -> i64 {
    let exp = (level - 1).max(0) as i32;
    let raw = (100.0 * 1.35_f64.powi(exp)).round() as i64;
    raw.max(100)
}

fn nowIsoMs(now: DateTime<Utc>) -> String {
    now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn parseIsoMs(raw: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|dt| dt.timestamp_millis())
}

fn isSameCalendarDay(isoA: &str, isoB: &str) -> bool {
    isoA.len() >= 10 && isoB.len() >= 10 && isoA.get(..10) == isoB.get(..10)
}

fn isYesterdayCalendarDay(lastIso: &str, nowIso: &str) -> bool {
    let Some(a) = lastIso.get(..10).and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()) else {
        return false;
    };
    let Some(b) = nowIso.get(..10).and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()) else {
        return false;
    };
    b.signed_duration_since(a).num_days() == 1
}

fn truncateChars(text: &str, maxChars: usize) -> String {
    text.chars().take(maxChars).collect()
}

fn appendPetLog(state: &mut FishPetState, event: &str, detail: &str, timestamp: &str) {
    let mut next = Vec::with_capacity(maxLogCount);
    next.push(FishPetLogEntry {
        timestamp: timestamp.to_owned(),
        event: event.to_owned(),
        detail: truncateChars(detail, 400),
        mood: state.mood.clone(),
    });
    next.extend(state.recentLogs.iter().take(maxLogCount - 1).cloned());
    state.recentLogs = next;
}

fn createInitialPetState(config: &FishPetConfig, now: DateTime<Utc>) -> FishPetState {
    let nowIso = nowIsoMs(now);
    let petName = if config.petName.trim().is_empty() {
        "大肥鱼".to_owned()
    } else {
        config.petName.trim().to_owned()
    };
    FishPetState {
        petName,
        mood: "idle".to_owned(),
        satiety: 82,
        happiness: 86,
        energy: 90,
        tokensFed: 0,
        level: 1,
        xp: 0,
        nextLevelXp: calcNextLevelXp(1),
        streakDays: 1,
        lastFedAt: nowIso.clone(),
        lastInteractAt: nowIso.clone(),
        lastUpdatedAt: nowIso.clone(),
        bubbleText: "咕噜咕噜~ 大肥鱼桌面伴侣已就位，随时准备陪你干活（顺便等投喂）！".to_owned(),
        currentActivity: "水面待机中".to_owned(),
        recentLogs: vec![FishPetLogEntry {
            timestamp: nowIso,
            event: "init".to_owned(),
            detail: "大肥鱼伴侣初始化完成".to_owned(),
            mood: "idle".to_owned(),
        }],
        overlayUrl: None,
    }
}

fn applyNaturalDecay(state: &mut FishPetState, config: &FishPetConfig, now: DateTime<Utc>) {
    let nowMs = now.timestamp_millis();
    let elapsedMinutes = parseIsoMs(&state.lastUpdatedAt)
        .map(|lastMs| ((nowMs - lastMs) as f64 / 60_000.0).max(0.0))
        .unwrap_or(0.0);
    if !config.petName.trim().is_empty() {
        state.petName = config.petName.trim().to_owned();
    } else if state.petName.is_empty() {
        state.petName = "大肥鱼".to_owned();
    }

    if elapsedMinutes >= 2.0 {
        let hours = elapsedMinutes / 60.0;
        let appetiteRate = config.appetiteRate.clamp(1, 20) as f64;
        let satietyDrop = hours * appetiteRate;
        let happinessDrop = hours * if state.satiety < 30 { 4.5 } else { 2.2 };
        let energyDelta = if state.mood == "sleeping" {
            hours * 14.0
        } else {
            -hours * 3.2
        };

        state.satiety = clampFloat(state.satiety as f64 - satietyDrop, 0, 100);
        state.happiness = clampFloat(state.happiness as f64 - happinessDrop, 0, 100);
        state.energy = clampFloat(state.energy as f64 + energyDelta, 0, 100);
        state.lastUpdatedAt = nowIsoMs(now);

        if state.satiety <= 20 && state.mood != "eating" {
            state.mood = "confused".to_owned();
            state.bubbleText =
                "咕噜噜……肚皮贴后背啦！没有小鱼干和 Token，鱼鳍都抬不起来了~".to_owned();
            state.currentActivity = "饿得眼冒金星".to_owned();
        } else if state.energy <= 18 && state.mood != "sleeping" {
            state.mood = "sleeping".to_owned();
            state.bubbleText = "眼皮好沉……本鱼先趴在水草上充会儿电 zZZ".to_owned();
            state.currentActivity = "趴窝补觉中".to_owned();
        }
    }
}

fn normalizeLoadedState(
    raw: Option<&Value>,
    config: &FishPetConfig,
    now: DateTime<Utc>,
) -> FishPetState {
    let fallback = createInitialPetState(config, now);
    let Some(Value::Object(map)) = raw else {
        return fallback;
    };
    let strField = |key: &str| map.get(key).and_then(Value::as_str);
    let numField = |key: &str| map.get(key).and_then(Value::as_f64);

    let validMood = strField("mood")
        .filter(|m| moods.contains(m))
        .unwrap_or(&fallback.mood)
        .to_owned();
    let level = clampFloat(numField("level").unwrap_or(fallback.level as f64), 1, 999);
    let mut recentLogs = Vec::new();
    if let Some(Value::Array(items)) = map.get("recentLogs") {
        for item in items.iter().take(maxLogCount) {
            let Some(entry) = item.as_object() else {
                continue;
            };
            let ts = entry
                .get("timestamp")
                .and_then(Value::as_str)
                .map(|s| truncateChars(s, 64))
                .unwrap_or_else(|| fallback.lastUpdatedAt.clone());
            let ev = entry
                .get("event")
                .and_then(Value::as_str)
                .map(|s| truncateChars(s, 64))
                .unwrap_or_else(|| "event".to_owned());
            let detail = entry
                .get("detail")
                .and_then(Value::as_str)
                .map(|s| truncateChars(s, 400))
                .unwrap_or_default();
            let entryMood = entry
                .get("mood")
                .and_then(Value::as_str)
                .filter(|m| moods.contains(m))
                .unwrap_or(&validMood)
                .to_owned();
            recentLogs.push(FishPetLogEntry {
                timestamp: ts,
                event: ev,
                detail,
                mood: entryMood,
            });
        }
    }
    let overlayUrl = strField("overlayUrl")
        .filter(|u| {
            url::Url::parse(u).is_ok_and(|parsed| {
                parsed.scheme() == "http"
                    && parsed.host_str() == Some("127.0.0.1")
                    && parsed.port().is_some()
                    && parsed.username().is_empty()
                    && parsed.password().is_none()
            })
        })
        .map(|s| truncateChars(s, 256));

    let petName = strField("petName")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| truncateChars(s, 40))
        .unwrap_or_else(|| fallback.petName.clone());

    let mut state = FishPetState {
        petName,
        mood: validMood,
        satiety: clampFloat(numField("satiety").unwrap_or(fallback.satiety as f64), 0, 100),
        happiness: clampFloat(numField("happiness").unwrap_or(fallback.happiness as f64), 0, 100),
        energy: clampFloat(numField("energy").unwrap_or(fallback.energy as f64), 0, 100),
        tokensFed: (numField("tokensFed").unwrap_or(0.0).trunc() as i64).clamp(0, 1_000_000_000_000),
        level,
        xp: (numField("xp").unwrap_or(0.0).trunc() as i64).clamp(0, 1_000_000_000),
        nextLevelXp: clampFloat(
            numField("nextLevelXp").unwrap_or(calcNextLevelXp(level) as f64),
            100,
            10_000_000,
        ),
        streakDays: (numField("streakDays").unwrap_or(1.0).trunc() as i64).clamp(1, 1_000_000),
        lastFedAt: strField("lastFedAt")
            .map(|s| truncateChars(s, 64))
            .unwrap_or(fallback.lastFedAt),
        lastInteractAt: strField("lastInteractAt")
            .map(|s| truncateChars(s, 64))
            .unwrap_or(fallback.lastInteractAt),
        lastUpdatedAt: strField("lastUpdatedAt")
            .map(|s| truncateChars(s, 64))
            .unwrap_or(fallback.lastUpdatedAt),
        bubbleText: strField("bubbleText")
            .filter(|s| !s.trim().is_empty())
            .map(|s| truncateChars(s, 500))
            .unwrap_or(fallback.bubbleText),
        currentActivity: strField("currentActivity")
            .filter(|s| !s.trim().is_empty())
            .map(|s| truncateChars(s, 300))
            .unwrap_or(fallback.currentActivity),
        recentLogs: if recentLogs.is_empty() {
            fallback.recentLogs
        } else {
            recentLogs
        },
        overlayUrl,
    };
    applyNaturalDecay(&mut state, config, now);
    state
}

fn reduceCompanionState(
    state: &mut FishPetState,
    activityType: &str,
    taskDetail: Option<&str>,
    now: DateTime<Utc>,
) {
    let nowIso = nowIsoMs(now);
    let (mood, stage, bubbles) = activityDescriptor(activityType);
    let trimmedDetail = taskDetail.map(str::trim).unwrap_or("");
    let seed = now.timestamp_millis() + (trimmedDetail.encode_utf16().count() as i64) * 13;
    let baseBubble = pickVariant(bubbles, seed);

    state.mood = mood.to_owned();
    state.currentActivity = truncateChars(
        &if trimmedDetail.is_empty() {
            stage.to_owned()
        } else {
            format!("{stage} · {trimmedDetail}")
        },
        300,
    );
    state.bubbleText = truncateChars(
        &if trimmedDetail.is_empty() {
            baseBubble.to_owned()
        } else {
            format!("{baseBubble}（正在处理：{trimmedDetail}）")
        },
        500,
    );
    if activityType != "idle" {
        state.energy = clampFloat((state.energy - 2) as f64, 5, 100);
        state.happiness = clampFloat((state.happiness + 1) as f64, 0, 100);
    }
    state.lastUpdatedAt = nowIso.clone();
    let detail = state.currentActivity.clone();
    appendPetLog(state, "activity", &detail, &nowIso);
}

fn feedTokens(
    state: &mut FishPetState,
    tokenAmount: i64,
    foodLabel: Option<&str>,
    now: DateTime<Utc>,
) -> (bool, i64) {
    let nowIso = nowIsoMs(now);
    let safeTokens = tokenAmount.clamp(10, 1_000_000);
    let foodName = foodLabel
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("香脆 Token 小鱼干");

    if isYesterdayCalendarDay(&state.lastFedAt, &nowIso) {
        state.streakDays += 1;
    } else if !isSameCalendarDay(&state.lastFedAt, &nowIso) && state.streakDays < 1 {
        state.streakDays = 1;
    }

    let satietyGain = clampFloat(((safeTokens as f64).sqrt() * 0.9).round(), 8, 65);
    let happinessGain = clampFloat(((safeTokens as f64 + 10.0).log10() * 7.0).round(), 6, 35);
    let energyGain = clampFloat((satietyGain as f64 * 0.45).round(), 5, 30);
    let xpGain = ((safeTokens as f64 / 12.0).round() as i64).max(15);

    state.tokensFed += safeTokens;
    state.satiety = (state.satiety + satietyGain).clamp(0, 100);
    state.happiness = (state.happiness + happinessGain).clamp(0, 100);
    state.energy = (state.energy + energyGain).clamp(0, 100);
    state.xp += xpGain;

    let mut levelsGained = 0i64;
    while state.xp >= state.nextLevelXp && state.level < 999 {
        state.xp -= state.nextLevelXp;
        state.level += 1;
        state.nextLevelXp = calcNextLevelXp(state.level);
        levelsGained += 1;
    }

    let leveledUp = levelsGained > 0;
    state.mood = if leveledUp {
        "excited".to_owned()
    } else {
        "eating".to_owned()
    };
    state.lastFedAt = nowIso.clone();
    state.lastInteractAt = nowIso.clone();
    state.lastUpdatedAt = nowIso.clone();
    state.currentActivity = truncateChars(&format!("享用「{foodName}」(+{safeTokens} Tokens)"), 300);

    state.bubbleText = if leveledUp {
        format!(
            "嗷呜！吞下 {safeTokens} Token 的「{foodName}」，直接突破到 Lv.{}！本鱼现在的算力强得可怕！",
            state.level
        )
    } else if state.satiety >= 95 {
        format!(
            "嗝~ 吃了「{foodName}」({safeTokens} Tokens)，肚皮已经圆得像河豚啦，再喂就要变成球滚走了！"
        )
    } else {
        format!(
            "咔嚓咔嚓！这波「{foodName}」({safeTokens} Tokens) 味道绝佳，勉强分你一半好运气吧~"
        )
    };

    let suffix = if leveledUp {
        format!("，升级至 Lv.{}", state.level)
    } else {
        String::new()
    };
    appendPetLog(
        state,
        "feed",
        &format!("投喂 {foodName} (+{safeTokens} Tokens, +{xpGain} XP){suffix}"),
        &nowIso,
    );
    (leveledUp, levelsGained)
}

fn interactWithPet(state: &mut FishPetState, interactionType: &str, now: DateTime<Utc>) {
    let nowIso = nowIsoMs(now);
    match interactionType {
        "pat" => {
            state.mood = "excited".to_owned();
            state.happiness = (state.happiness + 9).clamp(0, 100);
            state.xp += 12;
            state.currentActivity = "享受摸头杀中".to_owned();
            state.bubbleText =
                "唔~ 勉强允许你摸一下鱼头哦！看在你手法这么温柔的份上，心情 +9~".to_owned();
        }
        "poke" => {
            state.mood = if state.satiety < 35 {
                "confused".to_owned()
            } else {
                "excited".to_owned()
            };
            state.happiness = (state.happiness + 5).clamp(0, 100);
            state.xp += 8;
            state.currentActivity = "被戳圆肚皮弹一下".to_owned();
            state.bubbleText =
                "喂喂！别老戳本鱼Q弹的腮帮子和肚皮，那叫战略性算力脂肪，不叫胖！".to_owned();
        }
        "bubble" => {
            state.mood = "idle".to_owned();
            state.happiness = (state.happiness + 6).clamp(0, 100);
            state.xp += 10;
            state.currentActivity = "在水里吐七彩泡泡".to_owned();
            state.bubbleText =
                "噗噜噜~ ○o｡. 吐出一串圆滚滚的彩虹幸运泡泡，帮你把 Bug 全兜走！".to_owned();
        }
        "nap" => {
            state.mood = "sleeping".to_owned();
            state.energy = (state.energy + 25).clamp(0, 100);
            state.happiness = (state.happiness + 4).clamp(0, 100);
            state.currentActivity = "抱紧尾巴呼呼大睡".to_owned();
            state.bubbleText =
                "哈欠~ 既然你允许了，那本鱼就心安理得眯一会儿咯，有活随时喊我 zZZ".to_owned();
        }
        _ => {
            state.mood = "idle".to_owned();
            state.energy = state.energy.max(65).clamp(0, 100);
            state.currentActivity = "鲤鱼打挺清醒待命".to_owned();
            state.bubbleText =
                "一个激灵甩尾醒来！本鱼刚刚只是在闭目冥想架构，才没有流口水呢！".to_owned();
        }
    }

    while state.xp >= state.nextLevelXp && state.level < 999 {
        state.xp -= state.nextLevelXp;
        state.level += 1;
        state.nextLevelXp = calcNextLevelXp(state.level);
    }

    state.lastInteractAt = nowIso.clone();
    state.lastUpdatedAt = nowIso.clone();
    let detail = format!("{interactionType}: {}", state.currentActivity);
    appendPetLog(state, "interact", &detail, &nowIso);
}

fn updatePetMood(
    state: &mut FishPetState,
    mood: &str,
    bubbleText: Option<&str>,
    now: DateTime<Utc>,
) {
    let nowIso = nowIsoMs(now);
    state.mood = mood.to_owned();
    let chosen = bubbleText
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| pickVariant(moodBubbles(mood), now.timestamp_millis()));
    state.bubbleText = truncateChars(chosen, 500);
    state.lastUpdatedAt = nowIso.clone();
    let detail = format!("切换心情为 {mood}：{}", state.bubbleText);
    appendPetLog(state, "mood", &detail, &nowIso);
}

fn stateToValue(state: &FishPetState) -> Value {
    let logs: Vec<Value> = state
        .recentLogs
        .iter()
        .map(|entry| {
            json!({
                "timestamp": entry.timestamp,
                "event": entry.event,
                "detail": entry.detail,
                "mood": entry.mood,
            })
        })
        .collect();
    let mut map = Map::new();
    map.insert("petName".into(), json!(state.petName));
    map.insert("mood".into(), json!(state.mood));
    map.insert("satiety".into(), json!(state.satiety));
    map.insert("happiness".into(), json!(state.happiness));
    map.insert("energy".into(), json!(state.energy));
    map.insert("tokensFed".into(), json!(state.tokensFed));
    map.insert("level".into(), json!(state.level));
    map.insert("xp".into(), json!(state.xp));
    map.insert("nextLevelXp".into(), json!(state.nextLevelXp));
    map.insert("streakDays".into(), json!(state.streakDays));
    map.insert("lastFedAt".into(), json!(state.lastFedAt));
    map.insert("lastInteractAt".into(), json!(state.lastInteractAt));
    map.insert("lastUpdatedAt".into(), json!(state.lastUpdatedAt));
    map.insert("bubbleText".into(), json!(state.bubbleText));
    map.insert("currentActivity".into(), json!(state.currentActivity));
    map.insert("recentLogs".into(), Value::Array(logs));
    if let Some(ref url) = state.overlayUrl {
        map.insert("overlayUrl".into(), json!(url));
    }
    Value::Object(map)
}

fn readIntInRange(value: &Value, min: i64, max: i64) -> Option<i64> {
    if let Some(n) = value.as_i64() {
        return (min..=max).contains(&n).then_some(n);
    }
    if let Some(n) = value.as_u64() {
        return i64::try_from(n).ok().filter(|v| (min..=max).contains(v));
    }
    if let Some(f) = value.as_f64()
        && f.is_finite()
        && f.fract() == 0.0
    {
        let n = f as i64;
        return (min..=max).contains(&n).then_some(n);
    }
    None
}

fn parseConfig(raw: &Map<String, Value>) -> Result<FishPetConfig, String> {
    for key in raw.keys() {
        if !matches!(
            key.as_str(),
            "petName" | "appetiteRate" | "autoOverlay" | "overlayPort"
        ) {
            return Err(format!("桌宠配置包含未知字段：{key}"));
        }
    }
    let petName = match raw.get("petName") {
        None | Some(Value::Null) => "大肥鱼".to_owned(),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() || trimmed.encode_utf16().count() > 40 {
                return Err("petName 必须是 1-40 字符的非空字符串".into());
            }
            trimmed.to_owned()
        }
        Some(_) => return Err("petName 必须是 1-40 字符的非空字符串".into()),
    };
    let appetiteRate = match raw.get("appetiteRate") {
        None | Some(Value::Null) => 5,
        Some(v) => readIntInRange(v, 1, 20)
            .ok_or_else(|| "appetiteRate 必须是 1 到 20 的整数".to_owned())?,
    };
    let autoOverlay = match raw.get("autoOverlay") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("autoOverlay 必须是布尔值".into()),
    };
    let overlayPort = match raw.get("overlayPort") {
        None | Some(Value::Null) => 19830,
        Some(v) => readIntInRange(v, 1024, 65535)
            .ok_or_else(|| "overlayPort 必须是 1024 到 65535 的整数".to_owned())?,
    };
    Ok(FishPetConfig {
        petName,
        appetiteRate,
        autoOverlay,
        overlayPort: overlayPort as u16,
    })
}

fn parseRequest(raw: &Map<String, Value>) -> Result<ParsedRequest, HostFailure> {
    for key in raw.keys() {
        if !matches!(
            key.as_str(),
            "action"
                | "tokens"
                | "foodLabel"
                | "mood"
                | "bubbleText"
                | "interactionType"
                | "activityType"
                | "taskDetail"
        ) {
            return Err(fail(400, "INVALID_INPUT", format!("桌宠操作包含未知参数：{key}")));
        }
    }
    let Some(action) = raw
        .get("action")
        .and_then(Value::as_str)
        .filter(|a| actions.contains(a))
    else {
        return Err(fail(400, "INVALID_INPUT", "不支持的大肥鱼桌宠动作"));
    };

    let tokens = match raw.get("tokens") {
        None => None,
        Some(v) => Some(
            readIntInRange(v, 10, 1_000_000)
                .ok_or_else(|| fail(400, "INVALID_INPUT", "tokens 必须是 10 到 1000000 的整数"))?,
        ),
    };
    let foodLabel = match raw.get("foodLabel") {
        None => None,
        Some(Value::String(s)) if s.trim().encode_utf16().count() <= 80 => {
            Some(s.trim().to_owned())
        }
        Some(_) => return Err(fail(400, "INVALID_INPUT", "foodLabel 长度不能超过 80")),
    };
    let mood = match raw.get("mood") {
        None => None,
        Some(Value::String(s)) if moods.contains(&s.as_str()) => Some(s.clone()),
        Some(_) => return Err(fail(400, "INVALID_INPUT", "mood 参数无效")),
    };
    let bubbleText = match raw.get("bubbleText") {
        None => None,
        Some(Value::String(s)) if s.trim().encode_utf16().count() <= 500 => {
            Some(s.trim().to_owned())
        }
        Some(_) => return Err(fail(400, "INVALID_INPUT", "bubbleText 长度不能超过 500")),
    };
    let interactionType = match raw.get("interactionType") {
        None => None,
        Some(Value::String(s)) if interactions.contains(&s.as_str()) => Some(s.clone()),
        Some(_) => return Err(fail(400, "INVALID_INPUT", "interactionType 参数无效")),
    };
    let activityType = match raw.get("activityType") {
        None => None,
        Some(Value::String(s)) if activities.contains(&s.as_str()) => Some(s.clone()),
        Some(_) => return Err(fail(400, "INVALID_INPUT", "activityType 参数无效")),
    };
    let taskDetail = match raw.get("taskDetail") {
        None => None,
        Some(Value::String(s)) if s.trim().encode_utf16().count() <= 200 => {
            Some(s.trim().to_owned())
        }
        Some(_) => return Err(fail(400, "INVALID_INPUT", "taskDetail 长度不能超过 200")),
    };

    Ok(ParsedRequest {
        action: action.to_owned(),
        tokens,
        foodLabel,
        mood,
        bubbleText,
        interactionType,
        activityType,
        taskDetail,
    })
}

async fn callCompanionWindow(
    services: &crate::plugins::PluginServices,
    serviceCtx: &ServiceContext,
    action: &str,
    args: Option<Value>,
) -> Result<Value, HostFailure> {
    let argsMap = match args {
        Some(Value::Object(map)) => map.into_iter().map(|(k, v)| (k, JsonValue(v))).collect(),
        None => HashMap::new(),
        _ => return Err(fail(400, "INVALID_INPUT", "服务参数无效")),
    };
    services
        .service
        .call(
            serviceCtx,
            HostServiceInput {
                service: HostServiceInputService::CompanionWindow,
                action: coda_contracts::HostId::try_from(action).expect("static action"),
                args: argsMap,
            },
        )
        .await
}

fn buildServiceContext(
    accountScope: Option<&str>,
    callId: &str,
    isOwner: bool,
    restricted: bool,
) -> ServiceContext {
    let instanceId = match accountScope {
        Some(acc) => format!("fishPet@{acc}"),
        None => "fishPet".to_owned(),
    };
    ServiceContext {
        instanceId,
        pluginId: "fishPet".to_owned(),
        callId: callId.to_owned(),
        workspaceId: None,
        codaId: None,
        isOwner,
        restricted,
        accountScope: accountScope.map(str::to_owned),
    }
}

async fn executeFishPetAction(
    services: &crate::plugins::PluginServices,
    serviceCtx: &ServiceContext,
    config: &FishPetConfig,
    input: ParsedRequest,
) -> Result<Value, HostFailure> {
    let loaded = callCompanionWindow(services, serviceCtx, "loadState", None).await?;
    let now = Utc::now();
    let mut state = normalizeLoadedState(loaded.get("state"), config, now);

    if config.autoOverlay && input.action != "closeOverlay" {
        let info = callCompanionWindow(
            services,
            serviceCtx,
            "open",
            Some(json!({
                "port": config.overlayPort,
                "petName": config.petName,
                "appetiteRate": config.appetiteRate,
                "state": stateToValue(&state),
            })),
        )
        .await?;
        if let Some(url) = info.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) {
            state.overlayUrl = Some(url.to_owned());
        }
    }

    let mut leveledUp = false;
    let mut levelsGained = 0i64;
    let summary: String;

    match input.action.as_str() {
        "status" => {
            summary = format!(
                "{} (Lv.{}) 当前状态：{} | 饱食度 {}% · 心情 {}% · 精力 {}% | 累计投喂 {} Tokens",
                state.petName,
                state.level,
                state.currentActivity,
                state.satiety,
                state.happiness,
                state.energy,
                state.tokensFed
            );
        }
        "feed" => {
            let (lvlUp, gained) =
                feedTokens(&mut state, input.tokens.unwrap_or(500), input.foodLabel.as_deref(), now);
            leveledUp = lvlUp;
            levelsGained = gained;
            let food = input
                .foodLabel
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("香脆 Token 小鱼干");
            summary = format!("{}享用了「{food}」：{}", state.petName, state.bubbleText);
        }
        "setMood" => {
            let targetMood = input.mood.as_deref().unwrap_or("idle");
            updatePetMood(&mut state, targetMood, input.bubbleText.as_deref(), now);
            summary = format!(
                "{}切换心情为 {targetMood}：{}",
                state.petName, state.bubbleText
            );
        }
        "sayBubble" => {
            let text = input
                .bubbleText
                .as_deref()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| fail(400, "INVALID_INPUT", "sayBubble 操作需要提供非空的 bubbleText 参数"))?;
            let currentMood = input.mood.as_deref().unwrap_or(&state.mood).to_owned();
            updatePetMood(&mut state, &currentMood, Some(text), now);
            summary = format!("{}说：“{}”", state.petName, state.bubbleText);
        }
        "interact" => {
            let kind = input.interactionType.as_deref().unwrap_or("pat");
            interactWithPet(&mut state, kind, now);
            summary = format!("与{}互动（{kind}）：{}", state.petName, state.bubbleText);
        }
        "activity" => {
            let act = input.activityType.as_deref().unwrap_or("thinking");
            reduceCompanionState(&mut state, act, input.taskDetail.as_deref(), now);
            summary = format!(
                "{}已同步工作状态（{}）：{}",
                state.petName, state.currentActivity, state.bubbleText
            );
        }
        "openOverlay" => {
            let info = callCompanionWindow(
                services,
                serviceCtx,
                "open",
                Some(json!({
                    "port": config.overlayPort,
                    "petName": config.petName,
                    "appetiteRate": config.appetiteRate,
                    "state": stateToValue(&state),
                })),
            )
            .await?;
            let url = info
                .get("url")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("http://127.0.0.1:{}", config.overlayPort));
            let nativeWindow = info.get("nativeWindow") == Some(&Value::Bool(true));
            state.overlayUrl = Some(url.clone());
            if nativeWindow {
                state.bubbleText =
                    "咕噜噜！本鱼的独立置顶桌面悬浮窗已经浮出水面啦，快来戳我！".to_owned();
                summary = format!("大肥鱼原生置顶桌面悬浮窗已弹出（本地同步地址：{url}）");
            } else {
                state.bubbleText = format!(
                    "咕噜噜！本鱼的独立桌面伴侣小窗已经在 {url} 浮出水面啦，快来戳我！"
                );
                summary = format!("大肥鱼本地桌面伴侣窗已启动：{url}");
            }
        }
        "closeOverlay" => {
            let closedRes = callCompanionWindow(services, serviceCtx, "close", None).await?;
            let closed = closedRes.get("closed") == Some(&Value::Bool(true));
            state.overlayUrl = None;
            state.bubbleText =
                "伴侣小窗先潜回海底休息啦，在对话框里随时喊本鱼出来哦~".to_owned();
            summary = if closed {
                "已关闭大肥鱼本地桌面伴侣窗".to_owned()
            } else {
                "大肥鱼本地桌面伴侣窗当前未开启".to_owned()
            };
        }
        _ => return Err(fail(400, "INVALID_INPUT", "不支持的大肥鱼桌宠动作")),
    }

    let serializedState = stateToValue(&state);
    callCompanionWindow(
        services,
        serviceCtx,
        "saveState",
        Some(json!({ "state": serializedState })),
    )
    .await?;
    let synced = callCompanionWindow(
        services,
        serviceCtx,
        "sync",
        Some(json!({ "state": serializedState })),
    )
    .await?;

    let mut result = Map::new();
    result.insert("action".into(), json!(input.action));
    result.insert("summary".into(), json!(summary));
    result.insert("state".into(), serializedState);
    if leveledUp {
        result.insert("leveledUp".into(), json!(true));
        result.insert("levelsGained".into(), json!(levelsGained));
    }
    result.insert(
        "overlayRunning".into(),
        json!(synced.get("running") == Some(&Value::Bool(true))),
    );
    Ok(Value::Object(result))
}

impl BuiltinToolPlugin for FishPetPlugin {
    fn id(&self) -> &'static str {
        "fishPet"
    }

    fn displayName(&self) -> &'static str {
        "大肥鱼桌宠"
    }

    fn description(&self) -> &'static str {
        "大肥鱼桌面伴侣与电子养成工具，支持工作状态联动、Token 投喂升级、摸头戳脸互动、傲娇台词气泡、对话内动态桌宠卡片与本地悬浮伴侣窗口。"
    }

    fn readme(&self) -> &'static str {
        readmeText
    }

    fn prompt(&self) -> &'static str {
        promptText
    }

    fn disabledOnFirstInstall(&self) -> bool {
        true
    }

    fn components(&self) -> &'static [&'static str] {
        &["fishPet"]
    }

    fn configRules(&self) -> Vec<Value> {
        vec![
            json!({
                "type": "input",
                "field": "petName",
                "title": "桌宠昵称",
                "value": "大肥鱼",
                "props": {
                    "placeholder": "默认：大肥鱼"
                },
                "info": "桌面伴侣与状态卡片中显示的宠物名称。"
            }),
            json!({
                "type": "inputNumber",
                "field": "appetiteRate",
                "title": "胃口消耗速率",
                "value": 5,
                "props": { "min": 1, "max": 20, "step": 1 },
                "info": "每小时自然消耗的饱食度基准值（1-20，默认 5）。"
            }),
            json!({
                "type": "switch",
                "field": "autoOverlay",
                "title": "自动开启桌宠",
                "value": false,
                "info": "调用大肥鱼工具时自动显示透明角色桌宠。"
            }),
            json!({
                "type": "inputNumber",
                "field": "overlayPort",
                "title": "本地伴侣窗端口",
                "value": 19830,
                "props": { "min": 1024, "max": 65535, "step": 1 },
                "info": "本地轻量桌宠悬浮页监听的 127.0.0.1 端口号（默认 19830）。"
            }),
        ]
    }

    fn validateConfig(&self, merged: Map<String, Value>) -> Result<Map<String, Value>, String> {
        let cfg = parseConfig(&merged)?;
        let mut out = Map::new();
        out.insert("petName".into(), json!(cfg.petName));
        out.insert("appetiteRate".into(), json!(cfg.appetiteRate));
        out.insert("autoOverlay".into(), json!(cfg.autoOverlay));
        out.insert("overlayPort".into(), json!(cfg.overlayPort));
        Ok(out)
    }

    fn describeTools(&self, config: &Map<String, Value>) -> Vec<BuiltinToolSpec> {
        let _ = parseConfig(config);
        let parameters = json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": actions,
                    "description": "Companion action. status: state and stats. feed: feed Token fish snacks to level up. setMood: change mood pose. sayBubble: show a given tsundere/companion speech bubble. interact: pat, poke belly, blow bubbles, nap or wake. activity: sync the current agent task state. openOverlay / closeOverlay: open or close the local floating desktop companion window."
                },
                "tokens": { "type": "integer", "minimum": 10, "maximum": 1000000, "description": "feed only: Token amount to feed. Default 500." },
                "foodLabel": { "type": "string", "maxLength": 80, "description": "feed only: food or reward name, e.g. '深海三文鱼刺身' or '修完 Bug 庆功罐头'." },
                "mood": { "type": "string", "enum": moods, "description": "setMood/sayBubble only: target mood (idle/thinking/reading/writing/executing/eating/sleeping/excited/confused)." },
                "bubbleText": { "type": "string", "maxLength": 500, "description": "Speech bubble text above the pet; required for sayBubble, optional for setMood." },
                "interactionType": { "type": "string", "enum": interactions, "description": "interact only: pat (head pat), poke (belly poke), bubble (blow bubbles), nap, wake. Default pat." },
                "activityType": { "type": "string", "enum": activities, "description": "activity only: current task phase (idle/thinking/reading/writing/executing/surfingQq/surfingBili). Default thinking." },
                "taskDetail": { "type": "string", "maxLength": 200, "description": "activity only: short summary of the current task, shown in the companion status bar." }
            },
            "required": ["action"],
            "additionalProperties": false
        });
        let descriptor: ToolDescriptor = serde_json::from_value(json!({
            "name": "fishPet",
            "description": "Summon or operate the desktop companion 大肥鱼 (Big Fat Fish): view status, feed Tokens to level up, pat or poke, show tsundere speech bubbles, sync work/browsing state, and open or close the local floating companion window.",
            "parameters": parameters,
        }))
        .expect("static fishPet tool descriptor");
        vec![BuiltinToolSpec {
            descriptor,
            guidelines: vec![
                "Call fishPet proactively when the owner asks about the pet's status, wants to pet or feed it, or celebrates finishing a key task stage.".into(),
                "The pet's persona is greedy, tsundere and soft-hearted behind a sharp tongue; keep a lively, cute ocean-companion voice in sayBubble and setMood.".into(),
            ],
            label: Some("大肥鱼桌宠".into()),
            executionMode: Some("sequential".into()),
        }]
    }

    fn execute<'a>(
        &'a self,
        ctx: BuiltinCallContext<'a>,
        _toolName: &'a str,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<BuiltinToolOutput, HostFailure>> {
        Box::pin(async move {
            if ctx.cancel.is_cancelled() {
                return Err(fail(409, "CANCELLED", "工具调用已取消"));
            }
            let config = parseConfig(ctx.config)
                .map_err(|msg| fail(400, "INVALID_INPUT", msg))?;
            let input = parseRequest(&args)?;
            let serviceCtx = buildServiceContext(
                ctx.trusted.accountScope.as_deref(),
                ctx.toolCallId,
                ctx.trusted.isOwner,
                ctx.trusted.restricted,
            );
            let result =
                executeFishPetAction(ctx.services, &serviceCtx, &config, input).await?;
            let pretty = serde_json::to_string_pretty(&result)
                .map_err(|_| fail(500, "INTERNAL", "无法序列化桌宠结果"))?;
            let kernel = toolResult(json!({
                "content": [{ "type": "text", "text": pretty }],
                "details": result,
            }))
            .map_err(|e| fail(500, "INTERNAL", e.to_string()))?;
            Ok(BuiltinToolOutput::fromResult(kernel))
        })
    }

    fn manage<'a>(
        &'a self,
        ctx: BuiltinManageContext<'a>,
        action: &'a str,
        _input: Map<String, Value>,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        Box::pin(async move {
            if action == "applyConfig" {
                return Ok(json!({ "applied": true }));
            }
            let config = parseConfig(ctx.config)
                .map_err(|msg| fail(400, "INVALID_INPUT", msg))?;
            let serviceCtx = buildServiceContext(
                ctx.trusted.accountScope.as_deref(),
                ctx.callId,
                ctx.trusted.isOwner,
                ctx.trusted.restricted,
            );
            let toolAction = if action == "toggle" {
                let statusRes = executeFishPetAction(
                    ctx.services,
                    &serviceCtx,
                    &config,
                    ParsedRequest {
                        action: "status".into(),
                        tokens: None,
                        foodLabel: None,
                        mood: None,
                        bubbleText: None,
                        interactionType: None,
                        activityType: None,
                        taskDetail: None,
                    },
                )
                .await?;
                if statusRes.get("overlayRunning") == Some(&Value::Bool(true)) {
                    "closeOverlay"
                } else {
                    "openOverlay"
                }
            } else {
                match action {
                    "status" => "status",
                    "open" | "openOverlay" => "openOverlay",
                    "close" | "closeOverlay" => "closeOverlay",
                    _ => return Err(fail(400, "INVALID_INPUT", "未知的大肥鱼桌宠管理动作")),
                }
            };
            let res = executeFishPetAction(
                ctx.services,
                &serviceCtx,
                &config,
                ParsedRequest {
                    action: toolAction.into(),
                    tokens: None,
                    foodLabel: None,
                    mood: None,
                    bubbleText: None,
                    interactionType: None,
                    activityType: None,
                    taskDetail: None,
                },
            )
            .await?;
            let running = res.get("overlayRunning") == Some(&Value::Bool(true));
            let mut out = json!({ "running": running });
            if let Some(url) = res
                .get("state")
                .and_then(|s| s.get("overlayUrl"))
                .and_then(Value::as_str)
            {
                out["url"] = json!(url);
            }
            Ok(out)
        })
    }
}
