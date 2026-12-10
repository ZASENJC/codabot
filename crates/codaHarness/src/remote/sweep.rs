//! 远端缓存目录的清扫、痕迹统计与清理（设计 §4.6、§5.7 第 3、4 级）。
//! 所有脚本只作用于 `<cacheRoot>`（`${XDG_CACHE_HOME:-~/.cache}/coda-harness`）与受管 tmux socket。
//! 脚本经 stdin 交给远端 `sh` 执行：不受登录 shell 种类与引号规则影响，也不占命令行长度。

use super::RemoteHub;
use super::RemoteError;
use super::api::Footprint;
use super::remoteExec::ExecOptions;
use super::remoteShell::{cacheRootExpr, shellQuote, tmuxBase, validUploadKey};
use bytes::Bytes;
use std::time::Duration;

/// 上传文件的保留时长（分钟）。
const uploadKeepMinutes: u32 = 24 * 60;
/// 推回暂存批目录的保留时长（分钟）。
const stageKeepMinutes: u32 = 24 * 60;
/// 普通终端（键为终端 id）的上传目录在本机已无对应终端时，需闲置这么久才算孤儿：
/// 其他电脑上的普通终端本机无从知晓，不能一见到就删（tmux 会话名在共享的受管 server 上可查，不受此限）。
const plainOrphanMinutes: u32 = 6 * 60;
/// 回收目录内容的保留天数。
const trashKeepDays: u32 = 7;
/// 远端助手旧版本目录闲置多少天后清除（每次启动都会刷新目录时间；被清掉后下次使用时重新部署）。
const agentKeepDays: u32 = 30;
/// 清扫的间隔。
pub(super) const sweepInterval: Duration = Duration::from_secs(3600);

/// 远端 `sh` 的启动命令：先读完 stdin 再 `eval`，脚本里的命令不会误吞脚本本身。
const shellRunner: &str = "sh -c 'eval \"$(cat)\"'";

/// 在远端执行一段脚本，返回标准输出文本；非零退出视为失败。
pub(super) async fn runScript(hub: &RemoteHub, hostId: &str, script: &str, timeout: Duration) -> Result<String, RemoteError> {
    let options = ExecOptions { timeout, maxOutput: 256 * 1024, stdin: Some(Bytes::from(script.to_owned())) };
    let output = hub.connections.exec(hostId, shellRunner, options).await?;
    if !output.success() {
        return Err(RemoteError::new(502, None, "远端命令执行失败"));
    }
    Ok(output.stdoutText())
}

/// 解析远端缓存根目录的绝对路径（每个连接代次只解析一次）。
pub(super) async fn resolveRoot(hub: &RemoteHub, hostId: &str) -> Result<String, RemoteError> {
    let epoch = hub.connections.epoch(hostId);
    if let Some(root) = hub.files.cachedRoot(hostId, epoch) {
        return Ok(root);
    }
    let script = format!("printf '%s' \"{cacheRootExpr}\"");
    let root = runScript(hub, hostId, &script, Duration::from_secs(15)).await?;
    if !root.starts_with('/') || root.contains('\n') || root.len() > 1024 {
        return Err(RemoteError::new(502, None, "无法确定远端缓存目录"));
    }
    hub.files.storeRoot(hostId, epoch, &root);
    Ok(root)
}

/// 清扫脚本：删除没有存活会话对应的上传目录、过期上传文件、过期回收内容与过期推回暂存批次。
fn sweepScript(root: &str, liveKeys: &[String]) -> String {
    let live: Vec<&str> = liveKeys.iter().map(String::as_str).filter(|k| validUploadKey(k)).collect();
    format!(
        r#"R={root}
case "$R" in /*) ;; *) exit 1;; esac
realR=$(cd -P -- "$R" 2>/dev/null && pwd -P) || realR="$R"
LIVE=" {live} "
if [ -d "$R/uploads" ]; then
  out=$({tmux} list-sessions -F '#{{session_name}}' 2>&1); rc=$?
  ok=1
  if [ $rc -ne 0 ]; then
    case "$out" in *"no server running"*|*"No such file"*|*"error connecting"*) out="";; *) ok=0;; esac
  fi
  if [ $ok -eq 1 ]; then
    for k in $out; do LIVE="$LIVE$k "; done
    for k in $(ls -1 "$R/uploads" 2>/dev/null); do
      case "$k" in ""|*[!a-z0-9_-]*) continue;; esac
      case "$LIVE" in *" $k "*) continue;; esac
      case "$k" in
        coda-*) rm -rf -- "$R/uploads/$k";;
        *) [ -n "$(find "$R/uploads/$k" -maxdepth 0 -mmin +{orphanMin} 2>/dev/null)" ] && rm -rf -- "$R/uploads/$k";;
      esac
    done
  fi
  find "$R/uploads" -type f -mmin +{keepMin} -exec rm -f -- {{}} + 2>/dev/null
fi
if [ -d "$R/trash" ]; then
  find "$R/trash" -mindepth 1 -maxdepth 1 -mtime +{trashDays} -exec rm -rf -- {{}} + 2>/dev/null
fi
if [ -d "$R/agent" ]; then
  find "$R/agent" -mindepth 1 -maxdepth 1 -mtime +{agentDays} -exec rm -rf -- {{}} + 2>/dev/null
fi
if [ -d "$R/sync" ] && [ ! -L "$R/sync" ]; then
  for d in "$R"/sync/*/stage; do
    [ -d "$d" ] && [ ! -L "$d" ] && [ ! -L "${{d%/stage}}" ] || continue
    real=$(cd -P -- "$d" 2>/dev/null && pwd -P) || continue
    case "$real" in "$realR"/*) ;; *) continue;; esac
    find "$d" -mindepth 1 -maxdepth 1 -mmin +{stageMin} -exec rm -rf -- {{}} + 2>/dev/null
  done
fi
exit 0
"#,
        root = shellQuote(root),
        live = live.join(" "),
        tmux = tmuxBase,
        keepMin = uploadKeepMinutes,
        stageMin = stageKeepMinutes,
        trashDays = trashKeepDays,
        agentDays = agentKeepDays,
        orphanMin = plainOrphanMinutes,
    )
}

/// 对一台主机执行一次清扫；失败只忽略（下一小时再试）。
pub(super) async fn sweepHost(hub: &RemoteHub, hostId: &str) {
    let Ok(root) = resolveRoot(hub, hostId).await else { return };
    let live = hub.liveUploadKeys(hostId);
    let _ = runScript(hub, hostId, &sweepScript(&root, &live), Duration::from_secs(60)).await;
}

fn footprintScript(root: &str) -> String {
    format!(
        r#"R={root}
case "$R" in /*) ;; *) exit 1;; esac
u=$(du -sk "$R/uploads" 2>/dev/null | cut -f1)
n=$(find "$R/uploads" -type f 2>/dev/null | wc -l)
t=0
[ -n "$(find "$R/trash" -type f 2>/dev/null | head -n 1)" ] && t=$(du -sk "$R/trash" 2>/dev/null | cut -f1)
a=0
[ -n "$(find "$R/agent" -type f 2>/dev/null | head -n 1)" ] && a=$(du -sk "$R/agent" 2>/dev/null | cut -f1)
s=$({tmux} list-sessions -F x 2>/dev/null | wc -l)
echo "${{u:-0}} ${{n:-0}} ${{t:-0}} ${{s:-0}} ${{a:-0}}"
"#,
        root = shellQuote(root),
        tmux = tmuxBase,
    )
}

fn clearScript(root: &str, killSessions: bool) -> String {
    let kill = if killSessions { format!("{tmuxBase} kill-server >/dev/null 2>&1\n") } else { String::new() };
    // `bin/`（打开网址的转交脚本）还开着的终端要用，只在同时结束受管会话时清掉；下次打开终端会重新生成。
    let dirs = if killSessions { "uploads trash agent bin" } else { "uploads trash agent" };
    format!(
        r#"R={root}
case "$R" in /*) ;; *) exit 1;; esac
for d in {dirs}; do
  [ -d "$R/$d" ] && find "$R/$d" -mindepth 1 -maxdepth 1 -exec rm -rf -- {{}} +
done
{kill}exit 0
"#,
        root = shellQuote(root),
    )
}

/// 解析统计脚本的单行输出：`<uploadsKiB> <uploadsFiles> <trashKiB> <sessions> <agentKiB>`。
fn parseFootprint(text: &str) -> Result<Footprint, RemoteError> {
    let fields: Vec<u64> = text.split_whitespace().filter_map(|f| f.parse().ok()).collect();
    let [uploadsKiB, uploadsFiles, trashKiB, sessions, agentKiB] = fields[..] else {
        return Err(RemoteError::new(502, None, "无法读取远端痕迹统计"));
    };
    // 空目录的 `du` 也会计目录自身占用，没有文件时按 0 计
    let uploadsBytes = if uploadsFiles == 0 { 0 } else { uploadsKiB * 1024 };
    Ok(Footprint { uploadsBytes, uploadsFiles, trashBytes: trashKiB * 1024, managedSessions: sessions as u32, agentBytes: agentKiB * 1024 })
}

pub(super) async fn measure(hub: &RemoteHub, hostId: &str) -> Result<Footprint, RemoteError> {
    let root = resolveRoot(hub, hostId).await?;
    let text = runScript(hub, hostId, &footprintScript(&root), Duration::from_secs(30)).await?;
    parseFootprint(&text)
}

pub(super) async fn clear(hub: &RemoteHub, hostId: &str, killSessions: bool) -> Result<Footprint, RemoteError> {
    let root = resolveRoot(hub, hostId).await?;
    runScript(hub, hostId, &clearScript(&root, killSessions), Duration::from_secs(60)).await?;
    measure(hub, hostId).await
}
