//! `run`：远端请求执行本机命令（设计 §7，`L-D6`；授权模式 §16，`L-D13`）。
//!
//! 按绑定的命令授权模式判定：逐条确认每条弹主人卡（只在 Coda 桌面）；智能允许规则先判、其余交给判断模型；
//! 完全访问直接执行。硬性禁止任何模式都拒绝；删除不确定、待审项与隐藏字符在逐条确认与智能允许下必须弹卡，完全访问不弹。放行后做同步屏障（同一绑定合并），
//! 按每台主机 4 条的上限排队，经宿主 [`LinkHost::run`](super::LinkHost::run) 执行，输出逐段过外传闸门后流式回传。

use super::paths::{self, display};
use super::{Ctx, LinkCommandReview, LinkFail, LinkReviewRequest, LinkRunOutcome, LinkRunRequest, exitData, exitTemp, nowMs};
use crate::remote::linkApi::{LinkCommandMode, LinkRunState, LinkRunView};
use crate::remote::sync::handoff::direct;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// 申明时限的上限（秒）。
const timeoutMax: u64 = 3600;
/// 单条命令回传总量上限；超出后只保留结尾。
const outputMax: usize = 16 << 20;
const tailKeep: usize = 256 << 10;
/// 合并后单段回传的上限。
const batchMax: usize = 64 << 10;
/// 命令原文上限。
const commandMax: usize = 64 << 10;
/// 同步屏障时限。
const barrierTimeout: Duration = Duration::from_secs(120);
/// 等主人处理待审项的上限。
const reviewWait: Duration = Duration::from_secs(1800);
/// 判断模型每条的时限（§16.4）。
const judgeTimeout: Duration = Duration::from_secs(30);

const optionAllow: &str = "允许";
const optionAllowSession: &str = "本次联调都允许这条命令";
const optionDeny: &str = "拒绝";
const optionReview: &str = "去处理";

/// 放行来源（写进审计，§16.5）。
const grantOwner: &str = "主人批准";
const grantSession: &str = "本次都允许";
const grantSmart: &str = "智能放行";
const grantFull: &str = "完全访问";

/// 多行命令只在卡上标出，不单独构成弹卡理由（§16.2）。
const multiLineWarning: &str = "多行命令（每一行都会执行）";

/// 同一绑定的同步屏障合并：屏障开始时间晚于请求到达时间的结果可以直接复用。
#[derive(Default)]
pub(crate) struct BarrierSlot {
    last: tokio::sync::Mutex<Option<(Instant, Result<(), LinkFail>)>>,
}

impl Clone for LinkFail {
    fn clone(&self) -> Self {
        Self { code: self.code, message: self.message.clone() }
    }
}

/// 卡片上展示的命令：控制字符转义，双向控制与零宽字符醒目标出。
fn describe(command: &str) -> (String, Vec<&'static str>) {
    let mut shown = String::with_capacity(command.len());
    let mut warnings = Vec::new();
    let warn = |w: &'static str, list: &mut Vec<&'static str>| {
        if !list.contains(&w) {
            list.push(w);
        }
    };
    for c in command.chars() {
        match c {
            '\n' => {
                warn(multiLineWarning, &mut warnings);
                shown.push_str("⏎\n");
            }
            '\t' => shown.push('\t'),
            '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}' => {
                warn("含 Unicode 双向控制字符，显示顺序可能与实际执行不同", &mut warnings);
                shown.push_str(&format!("⟦U+{:04X}⟧", c as u32));
            }
            // 零宽、不可见运算符、标签字符（人看不见、模型读得懂，可借此给判断模型夹带指令）、填充字符与变体选择符
            '\u{200B}'..='\u{200D}'
            | '\u{2060}'..='\u{2064}'
            | '\u{FEFF}'
            | '\u{00AD}'
            | '\u{206A}'..='\u{206F}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{034F}'
            | '\u{180B}'..='\u{180F}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{3164}'
            | '\u{FFA0}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{E0000}'..='\u{E007F}'
            | '\u{E0100}'..='\u{E01EF}' => {
                warn("含零宽或不可见字符", &mut warnings);
                shown.push_str(&format!("⟦U+{:04X}⟧", c as u32));
            }
            c if c.is_control() => {
                warn("含控制字符", &mut warnings);
                shown.push_str(&format!("⟦U+{:04X}⟧", c as u32));
            }
            c => shown.push(c),
        }
    }
    (shown, warnings)
}

fn updateRun(ctx: &Ctx, state: Option<LinkRunState>) {
    {
        let mut runs = ctx.link.runs.lock();
        match state {
            Some(state) => {
                if let Some(view) = runs.get_mut(&ctx.reqId) {
                    view.state = state;
                }
            }
            None => {
                runs.remove(&ctx.reqId);
            }
        }
    }
    ctx.hub.link.emit(&ctx.hub, &ctx.link);
}

/// 运行登记：结束（含出错、取消）时从状态里移除。
struct RunEntry<'a>(&'a Ctx);

impl Drop for RunEntry<'_> {
    fn drop(&mut self) {
        updateRun(self.0, None);
    }
}

/// 规则与模式判定（§16.3 第 3、4 步）：`Ok(Some(来源))` 直接执行，`Ok(None)` 出卡（`why` 写卡上的原因）。
async fn decide(ctx: &Ctx, command: &str, key: &(String, String), local: &std::path::Path, hidden: bool, why: &mut Option<String>) -> Result<Option<&'static str>, LinkFail> {
    let mode = ctx.hub.linkCommandMode(&ctx.link.bindingId).await;
    if hidden && mode != LinkCommandMode::Full {
        *why = Some("命令里有不可见或控制字符，需要你确认".to_owned());
        return Ok(None);
    }
    let request = LinkReviewRequest { command: command.to_owned(), cwd: local.to_path_buf(), cwdRel: key.1.clone(), workspace: ctx.root.clone(), mode };
    let host = ctx.linkHost()?;
    let review = tokio::select! {
        r = host.review(request) => r,
        () = ctx.cancel.cancelled() => return Err(LinkFail::denied("请求已取消")),
    };
    match review {
        Err(error) => *why = Some(format!("规则判定失败（{error}）")),
        Ok(LinkCommandReview::Blocked(reason)) => {
            return Err(LinkFail::denied(format!("{reason}。不要换写法绕过；确实需要时请主人自己在本机执行")));
        }
        Ok(LinkCommandReview::Confirm(reason)) => *why = Some(reason).filter(|r| !r.is_empty()),
        Ok(LinkCommandReview::Allow) => {
            ctx.reply.note("完全访问：直接执行").await;
            return Ok(Some(grantFull));
        }
        Ok(LinkCommandReview::Model { systemPrompt, prompt }) => {
            if ctx.link.judged.lock().contains(key) {
                ctx.reply.note("智能允许：判断模型已放行过这条命令，直接执行").await;
                return Ok(Some(grantSmart));
            }
            match judge(ctx, systemPrompt, prompt).await? {
                Ok(()) => {
                    ctx.link.judged.lock().insert(key.clone());
                    ctx.reply.note("智能允许：判断模型放行，直接执行").await;
                    return Ok(Some(grantSmart));
                }
                Err(reason) => *why = Some(format!("判断模型：{reason}")),
            }
        }
    }
    if mode != LinkCommandMode::Ask {
        ctx.reply.note("这条命令需要主人确认").await;
    }
    Ok(None)
}

/// 交给主人选的判断模型（§16.4）：`Ok(Ok(()))` 放行，`Ok(Err(原因))` 要主人确认；请求被取消时返回 `Err`。
async fn judge(ctx: &Ctx, systemPrompt: String, prompt: String) -> Result<Result<(), String>, LinkFail> {
    let modelId = match ctx.hub.linkConfig().await {
        Ok(config) => config.reviewModelId,
        Err(error) => return Ok(Err(format!("读取判断模型设置失败（{}）", error.message))),
    };
    let Some(modelId) = modelId else {
        return Ok(Err("没有设置判断模型（设置 → 模块 → Harness）".to_owned()));
    };
    ctx.reply.note("智能允许：判断模型审查中").await;
    let host = ctx.linkHost()?;
    let answer = tokio::select! {
        r = tokio::time::timeout(judgeTimeout, host.judge(modelId, systemPrompt, prompt)) => r,
        () = ctx.cancel.cancelled() => return Err(LinkFail::denied("请求已取消")),
    };
    Ok(match answer {
        Err(_) => Err(format!("{} 秒内没有回答", judgeTimeout.as_secs())),
        Ok(Err(error)) => Err(format!("调用失败（{error}）")),
        Ok(Ok(judgement)) if judgement.allow => Ok(()),
        Ok(Ok(judgement)) => Err(judgement.reason),
    })
}

/// 判定是否放行，返回放行来源。待审项存在时先让主人处理，处理完再判（「本次联调都允许」与智能允许都不免，完全访问不弹，§7.1、§16.2）；需要主人时出卡。
async fn approve(ctx: &Ctx, command: &str, cwdRel: &str, local: &std::path::Path, timeout: Option<u64>) -> Result<&'static str, LinkFail> {
    let key = (command.to_owned(), cwdRel.to_owned());
    let rt = ctx.hub.sync.runtime(&ctx.binding.bindingId).ok_or_else(|| LinkFail::unavailable("同步绑定不可用"))?;
    let (shown, warnings) = describe(command);
    let hidden = warnings.iter().any(|w| *w != multiLineWarning);
    let limit = match timeout {
        Some(s) => format!("{s} 秒（远端申明）"),
        None => "默认 600 秒，连续 120 秒无输出即停".to_owned(),
    };
    let started = Instant::now();
    loop {
        let reviews: Vec<String> = rt.reviews.lock().iter().map(|r| r.relPath.clone()).collect();
        if !reviews.is_empty() && ctx.hub.linkCommandMode(&ctx.link.bindingId).await != LinkCommandMode::Full {
            let mut list = reviews.iter().take(10).cloned().collect::<Vec<_>>().join("、");
            if reviews.len() > 10 {
                list.push_str(&format!(" 等 {} 项", reviews.len()));
            }
            let question = format!(
                "{source} 请求在本机执行：\n\n{shown}\n\n工作区里还有远端改动的可执行配置或 Agent 指令文件待审：{list}。\n这些文件可能改变命令的实际行为，请先在同步面板处理待审项，处理完后会重新出卡。",
                source = ctx.source
            );
            ctx.reply.note("等待主人先处理同步待审项").await;
            let choice = ctx.askOwner("远端联调：先处理待审项", &question, &[optionReview, optionDeny], json!({"command": command, "pendingReviews": reviews})).await?;
            if choice != optionReview {
                return Err(LinkFail::denied("主人拒绝执行（工作区有待审项）"));
            }
            loop {
                // 等待期间主人改成完全访问：不必再等待审项清空
                if rt.reviews.lock().is_empty() || ctx.hub.linkCommandMode(&ctx.link.bindingId).await == LinkCommandMode::Full {
                    break;
                }
                if started.elapsed() > reviewWait {
                    return Err(LinkFail::temp("等待主人处理待审项超时"));
                }
                tokio::select! {
                    () = tokio::time::sleep(Duration::from_secs(1)) => {}
                    () = ctx.cancel.cancelled() => return Err(LinkFail::denied("请求已取消")),
                }
            }
            continue;
        }
        if ctx.link.allowed.lock().contains(&key) {
            ctx.reply.note("这条命令已获「本次联调都允许」，直接执行").await;
            return Ok(grantSession);
        }
        let mut why = None;
        if let Some(grant) = decide(ctx, command, &key, local, hidden, &mut why).await? {
            if grant != grantFull && rt.reviews.lock().iter().next().is_some() {
                // 判定期间又落地了待审项：先处理待审项
                continue;
            }
            return Ok(grant);
        }
        let mut question = format!("{source} 请求在本机执行命令：\n\n{shown}\n\n执行目录：{dir}\n时限：{limit}", source = ctx.source, dir = local.display());
        if let Some(why) = &why {
            question.push_str(&format!("\n\n需要你确认：{why}"));
        }
        if !warnings.is_empty() {
            question.push_str(&format!("\n\n⚠ 注意：{}", warnings.join("；")));
        }
        question.push_str("\n\n命令以你的身份在本机运行，可访问整台电脑；远端写的代码（测试、脚本）会在本机执行。");
        ctx.reply.note(&format!("等待主人批准：{}", clipLine(command))).await;
        let args = json!({"command": command, "cwd": local.display().to_string(), "timeoutSecs": timeout, "warnings": warnings, "reason": why});
        let choice = ctx.askOwner("远端联调：执行本机命令", &question, &[optionAllow, optionAllowSession, optionDeny], args).await?;
        // 拒绝先于一切重判：出卡期间落地待审项或改了模式，都不能让主人拒绝过的命令再被放行
        if choice != optionAllow && choice != optionAllowSession {
            return Err(LinkFail::denied("主人拒绝执行这条命令"));
        }
        let pending = !rt.reviews.lock().is_empty();
        if pending && ctx.hub.linkCommandMode(&ctx.link.bindingId).await != LinkCommandMode::Full {
            // 出卡后又落地了待审项：重新出卡
            continue;
        }
        if choice == optionAllowSession {
            ctx.link.allowed.lock().insert(key);
        }
        return Ok(grantOwner);
    }
}

fn clipLine(command: &str) -> String {
    let line: String = command.chars().filter(|c| !c.is_control()).take(80).collect();
    if command.chars().count() > 80 { format!("{line}…") } else { line }
}

/// 同步屏障：把远端工作区的改动（含未提交的）直接同步到本机并核对，保证本机跑的是远端刚写的代码。
async fn barrier(ctx: &Ctx, arrived: Instant) -> Result<(), LinkFail> {
    let mut last = ctx.link.barrier.last.lock().await;
    if let Some((started, result)) = last.as_ref()
        && *started >= arrived
    {
        return result.clone();
    }
    let started = Instant::now();
    let done = async {
        let rt = ctx.hub.runtimeFor(&ctx.binding.bindingId)?;
        direct(&ctx.hub.arcSelf()?, &rt, ctx.link.unaligned, ctx.link.cancel.clone(), barrierTimeout).await
    };
    let result = match done.await {
        Ok(r) if !r.conflicts.is_empty() => {
            let names: Vec<String> = r.conflicts.iter().take(5).map(|c| c.relPath.clone()).collect();
            Err(LinkFail::new(exitData, format!("同步有未决冲突（{}），未执行；请主人先在同步面板处理", names.join("、"))))
        }
        Ok(r) if !r.verified => Err(LinkFail::new(exitData, format!("同步后两端核对不一致，未执行：{}", r.error.as_deref().unwrap_or("请稍后重试")))),
        Ok(r) => {
            // 文件已一致；本机 git 跟不上远端提交只提示，不拦命令
            if let Some(note) = r.note {
                ctx.reply.note(&format!("本机 git 没有跟上远端提交：{note}")).await;
            }
            Ok(())
        }
        Err(e) => Err(LinkFail::new(exitTemp, format!("同步屏障未完成：{}（未执行）", e.message))),
    };
    *last = Some((started, result.clone()));
    result
}

/// 外传闸门的本条命令策略：主人允许过一次就放行后续命中，拒绝过就把后续命中换成提示。
#[derive(Clone, Copy, PartialEq, Eq)]
enum SecretPolicy {
    Ask,
    Allow,
    Deny,
}

async fn gate(ctx: &Ctx, data: Vec<u8>, policy: &mut SecretPolicy) -> Vec<u8> {
    let text = String::from_utf8_lossy(&data);
    let hits = match ctx.linkHost() {
        Ok(host) => host.secretHits(&text),
        Err(_) => Vec::new(),
    };
    if hits.is_empty() || *policy == SecretPolicy::Allow {
        return data;
    }
    if *policy == SecretPolicy::Ask {
        *policy = match ctx.guardOutgoing(&text, "命令输出").await {
            Ok(()) => SecretPolicy::Allow,
            Err(_) => SecretPolicy::Deny,
        };
        if *policy == SecretPolicy::Allow {
            return data;
        }
    }
    format!("[这一段输出含疑似密钥（{}），主人未允许发往远端]\n", hits.join("、")).into_bytes()
}

pub(super) async fn run(ctx: &Ctx, args: &Value) -> Result<i32, LinkFail> {
    let arrived = Instant::now();
    let command = args.get("command").and_then(Value::as_str).unwrap_or("").to_owned();
    if command.trim().is_empty() {
        return Err(LinkFail::usage("缺少要执行的命令"));
    }
    if command.len() > commandMax {
        return Err(LinkFail::usage("命令过长（上限 64 KiB）"));
    }
    let timeout = match args.get("timeout") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().filter(|s| (1..=timeoutMax).contains(s)).ok_or_else(|| LinkFail::usage("--timeout 需要 1–3600 的秒数"))?),
    };
    let cwdRel = paths::mapPath(&ctx.binding.remotePath, &ctx.cwd, "")?;
    if let Some(reason) = ctx.exclusions().reason(&cwdRel) {
        return Err(LinkFail::outside(format!("执行目录 {}：{reason}", display(&cwdRel))));
    }
    let local = paths::existing(&ctx.root, &cwdRel).map_err(|_| LinkFail::outside(format!("本机没有对应的执行目录 {}（远端新建的目录可能还没同步过来）", display(&cwdRel))))?;
    if !local.is_dir() {
        return Err(LinkFail::outside(format!("{} 不是目录", display(&cwdRel))));
    }
    let host = ctx.linkHost()?;
    ctx.link.runs.lock().insert(
        ctx.reqId,
        LinkRunView { reqId: ctx.reqId.to_string(), command: command.clone(), cwd: cwdRel.clone(), terminal: ctx.source.clone(), state: LinkRunState::Approval, startedAt: nowMs() },
    );
    let _entry = RunEntry(ctx);
    let _permit = loop {
        updateRun(ctx, Some(LinkRunState::Approval));
        let grant = approve(ctx, &command, &cwdRel, &local, timeout).await?;
        *ctx.grant.lock() = Some(grant);
        updateRun(ctx, Some(LinkRunState::Queued));
        ctx.reply.note("已放行，正在同步屏障（拉齐远端刚写的代码）").await;
        tokio::select! {
            r = barrier(ctx, arrived) => r?,
            () = ctx.cancel.cancelled() => return Err(LinkFail::denied("请求已取消")),
        }
        let permit = match ctx.hostLink.runs.clone().try_acquire_owned() {
            Ok(permit) => permit,
            Err(_) => {
                ctx.reply.note("这台主机已有 4 条联调命令在运行，排队中").await;
                tokio::select! {
                    p = ctx.hostLink.runs.clone().acquire_owned() => p.map_err(|_| LinkFail::unavailable("联调已停止"))?,
                    () = ctx.cancel.cancelled() => return Err(LinkFail::denied("请求已取消")),
                }
            }
        };
        // 屏障拉回的远端改动、排队等名额期间后台同步落地的改动，都可能成为待审项（改过的 `package.json` 脚本、Agent 指令文件等）：
        // 拿到名额、马上要执行时再查一次，有就让出名额回到审批，主人处理完再判（§7.1）。智能允许与「本次联调都允许」的记录照旧。
        // 完全访问不停下来等主人，只在进度里注明；待审项仍留在同步面板，本机 Harness 的信任门照旧拦
        let pending = ctx.hub.sync.runtime(&ctx.binding.bindingId).map(|rt| rt.reviews.lock().len());
        let full = ctx.hub.linkCommandMode(&ctx.link.bindingId).await == LinkCommandMode::Full;
        // 凭完全访问放行的命令，屏障或排队期间到期或改了模式：回到审批，按现在的模式重判
        let lapsed = grant == grantFull && !full;
        match pending {
            Some(0) if !lapsed => break permit,
            Some(count) if full => {
                ctx.reply.note(&format!("工作区还有 {count} 个待审改动；完全访问：照常执行")).await;
                break permit;
            }
            _ => {}
        }
        drop(permit);
        *ctx.grant.lock() = None;
        ctx.reply.note(if lapsed { "完全访问已结束，重新审批" } else { "执行前又有待审项，重新审批" }).await;
    };
    updateRun(ctx, Some(LinkRunState::Running));
    let cancelled = Arc::new(AtomicBool::new(false));
    let watcher = {
        let (cancel, flag) = (ctx.cancel.clone(), cancelled.clone());
        tokio::spawn(async move {
            cancel.cancelled().await;
            flag.store(true, Ordering::SeqCst);
        })
    };
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(64);
    let request = LinkRunRequest { command, cwd: local, timeoutSecs: timeout };
    let flag = cancelled.clone();
    let job = tokio::task::spawn_blocking(move || {
        let mut output = |data: &[u8]| {
            let _ = tx.blocking_send(data.to_vec());
        };
        host.run(request, &mut output, &|| flag.load(Ordering::SeqCst))
    });
    let mut sent = 0usize;
    let mut tail: VecDeque<u8> = VecDeque::new();
    let mut dropped = 0usize;
    let mut policy = SecretPolicy::Ask;
    let mut remoteGone = false;
    while let Some(mut data) = rx.recv().await {
        while data.len() < batchMax {
            match rx.try_recv() {
                Ok(more) => data.extend_from_slice(&more),
                Err(_) => break,
            }
        }
        if remoteGone {
            continue;
        }
        if sent >= outputMax {
            dropped += data.len();
            tail.extend(data);
            while tail.len() > tailKeep {
                tail.pop_front();
            }
            continue;
        }
        let data = gate(ctx, data, &mut policy).await;
        sent += data.len();
        if !ctx.reply.out(&data).await {
            remoteGone = true;
            cancelled.store(true, Ordering::SeqCst);
        }
    }
    let outcome = job.await.unwrap_or(LinkRunOutcome::Failed("执行任务异常".to_owned()));
    watcher.abort();
    if dropped > 0 && !remoteGone {
        let kept: Vec<u8> = tail.into_iter().collect();
        ctx.reply.note(&format!("输出超过 16 MiB，中间省略 {} 字节，下面是结尾", dropped.saturating_sub(kept.len()))).await;
        let kept = gate(ctx, kept, &mut policy).await;
        ctx.reply.out(&kept).await;
    }
    match outcome {
        LinkRunOutcome::Exited(code) => Ok(code),
        LinkRunOutcome::TimedOut(secs) => Err(LinkFail::new(124, format!("超过时限 {secs} 秒，已停止整组进程"))),
        LinkRunOutcome::Idle => Err(LinkFail::new(124, "连续 120 秒没有输出，已停止整组进程（需要更久请用 --timeout 申明）")),
        LinkRunOutcome::Cancelled => Err(LinkFail::denied(if ctx.link.cancel.isCancelled() { "联调已停止，命令已停止" } else { "命令已停止" })),
        LinkRunOutcome::Failed(message) => Err(LinkFail::unavailable(format!("无法在本机执行：{message}"))),
    }
}
