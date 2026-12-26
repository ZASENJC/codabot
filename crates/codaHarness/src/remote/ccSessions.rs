//! 中栏 CC 会话索引（设计 harnessTermViewDesign §6.2）：`<data>/harness/ccSessions.json` 只存元数据
//! （会话 id、主机、远端目录、受管 tmux 会话名、标题、所属工程），不存会话内容。
//! 新建 = 在远端开受管 tmux 终端运行原版 CC TUI（`--session-id`，不用 `claude -p`）；Coda 重启后终端按 tmux 会话名接回并认领。

use super::api::{Adapter, CloseMode, Launch, OpenTerminal, OpenedBy, Persistence, TerminalStatus};
use super::convApi::{
    CcAttach, CcCreate, CcHistory, CcHistoryBatch, CcHistoryBatchGroup, CcHistoryBatchRequest,
    CcHistoryItem, CcPatch, CcSession, CcSessionList,
};
use super::hosts::{readJson, writeBytes};
use super::hubConversation::sessionIdOf;
use super::procTree::runSh;
use super::remoteShell::shellQuote;
use super::terminal::Terminal;
use super::transcript::validSessionId;
use super::transcriptTail::conversationRef;
use super::transcriptView::agyTitleFromContent;
use super::{RemoteError, RemoteHub};
use parking_lot::{MappedMutexGuard, Mutex, MutexGuard};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

const fileName: &str = "ccSessions.json";
/// 索引条目上限（超出时丢掉最久未更新的）。
const sessionsMax: usize = 200;
const titleMax: usize = 120;
/// 单目录历史接口缺省条数（草稿态历史选择器用）。
const historyDefault: usize = 30;
/// 按工作区批量扫描缺省条数（连上远程主机默认只读前 10 条主会话）。
const historyBatchDefault: usize = 10;
const historyCap: usize = 100;
const maxBatchWorkspaces: usize = 32;
/// 远端按工作区批量扫描可读主会话（单次 SSH 合并扫描一批工作区与多个内核）：
/// - Codex：按工作目录与 UUID 筛选有真人消息的主线程，跳过子代理与上下文注入；
/// - Claude Code：跳过 `agent-*` 与 `isSidechain`/`agentId` 子代理、筛掉空文件与仅含元数据/隐藏设置命令的记录，字节预过滤减少 JSON 解析；
/// - Antigravity：只读非凭据 `conversation_summaries.db`（一次打开、按时间倒序流式过滤子代理与 `conversation_parents`），
///   对命中工作区的 `brain/<uuid>/.../transcript.jsonl` 校验存在真实 `USER_INPUT`，每个 `(工作区, 适配器)` 找到 `limit + 1` 条后立刻停止。
const batchHistoryPy: &str = r#"import calendar, heapq, json, os, re, sqlite3, sys, time
from urllib.parse import quote, unquote

limit = max(1, min(100, int(sys.argv[1])))
adapters = [a for a in sys.argv[2].split(",") if a]
workspaces = sys.argv[3:]
scan_max = min(max(limit * 3, 24), 240)

def norm_path(p):
    if not p:
        return ""
    s = p.rstrip("/")
    return s if s else "/"

def enc(path):
    return "".join(c if ("0" <= c <= "9" or "A" <= c <= "Z" or "a" <= c <= "z") else "-" for c in path)

ws_norm = [norm_path(w) for w in workspaces]
ws_real = []
for w in ws_norm:
    try:
        ws_real.append(norm_path(os.path.realpath(w)))
    except OSError:
        ws_real.append(w)

if "claudeCode" in adapters:
    base = os.environ.get("CLAUDE_CONFIG_DIR") or os.path.join(os.path.expanduser("~"), ".claude")
    ansi_re = re.compile(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)")
    pasted_re = re.compile(r'(?:^|\n)<pasted_content id="([A-Za-z0-9_-]{1,32})">\r?\n(?:(.*?)\r?\n)?</pasted_content id="\1">(?=\r?\n|$)', re.DOTALL)
    hidden_cmds = {"/model", "/effort", "/fast", "/output-style", "/theme", "/config", "/statusline", "/vim", "/color", "/clear", "/exit", "/quit"}
    hidden_out = ("Set model to ", "Kept model as ", "Set effort level to ", "Effort level ", "Fast mode ", "Set output style to ", "Theme set to ")

    def tagged(text, tag):
        o = "<" + tag + ">"
        c = "</" + tag + ">"
        i = text.find(o)
        if i < 0:
            return None
        j = text.find(c, i + len(o))
        return None if j < 0 else text[i + len(o):j]

    def strip_leading_meta(text):
        while True:
            s = text.lstrip()
            matched = False
            for tag in ("system-reminder", "local-command-caveat"):
                o = "<" + tag + ">"
                c = "</" + tag + ">"
                if s.startswith(o):
                    j = s.find(c, len(o))
                    if j >= 0:
                        text = s[j + len(c):]
                        matched = True
                        break
            if not matched:
                return s

    def first_line(text):
        for ln in text.splitlines():
            s = ln.strip()
            if s:
                return s[:120]
        return ""

    def unwrap_pasted(text):
        if '<pasted_content id="' not in text:
            return text
        return pasted_re.sub(lambda m: ("\n" if m.group(0).startswith("\n") else "") + (m.group(2) or ""), text).strip()

    def check_user_text(text):
        s = strip_leading_meta(text).strip()
        if not s or s.startswith("[Request interrupted by user") or s.startswith("<task-notification>"):
            return False, ""
        if not s.startswith('<pasted_content id="'):
            cmd = tagged(text, "command-name")
            if cmd is not None:
                name = cmd.strip()
                if name in hidden_cmds:
                    return False, ""
                args = (tagged(text, "command-args") or "").strip()
                return True, (name + (" " + args if args else ""))[:120]
            bash_in = tagged(text, "bash-input")
            if bash_in is not None:
                return True, ("! " + bash_in.strip())[:120]
            outs = [tagged(text, t) for t in ("local-command-stdout", "local-command-stderr", "bash-stdout", "bash-stderr")]
            outs = [o for o in outs if o is not None]
            if outs:
                joined = ansi_re.sub("", "\n".join(o for o in outs if o.strip())).strip()
                if not joined or joined.startswith(hidden_out):
                    return False, ""
                return True, ""
        if s.startswith("<system-reminder>") or s.startswith("<local-command-caveat>"):
            return False, ""
        cleaned = unwrap_pasted(s)
        return (bool(cleaned), first_line(cleaned))

    def synthetic(rec):
        # 用户记录里由 CLI 自己写入的：提示、压缩后的摘要等
        return rec.get("isMeta") is True or rec.get("isCompactSummary") is True or rec.get("isVisibleInTranscriptOnly") is True

    def inspect_cc_record(rec, state):
        t = rec.get("type")
        if t == "ai-title":
            v = rec.get("aiTitle")
            if isinstance(v, str) and v.strip():
                state["ai_title"] = v.strip()
            return
        if t == "custom-title":
            v = rec.get("customTitle")
            if isinstance(v, str) and v.strip():
                state["custom_title"] = v.strip()
            return
        if rec.get("isSidechain") is True or rec.get("agentId"):
            if not state["seen_turn"] and t in ("user", "assistant", "attachment", "progress"):
                state["subagent"] = True
            return
        if t in ("user", "assistant"):
            state["seen_turn"] = True
        if t == "assistant":
            msg = rec.get("message")
            content = msg.get("content") if isinstance(msg, dict) else None
            if isinstance(content, str) and content.strip():
                state["readable"] = True
            elif isinstance(content, list):
                for b in content:
                    if not isinstance(b, dict):
                        continue
                    bt = b.get("type")
                    if bt == "tool_use" or (bt == "text" and isinstance(b.get("text"), str) and b["text"].strip()) or (bt == "thinking" and isinstance(b.get("thinking"), str) and b["thinking"].strip()):
                        state["readable"] = True
                        break
        elif t == "user":
            if synthetic(rec):
                return
            msg = rec.get("message")
            content = msg.get("content") if isinstance(msg, dict) else None
            if isinstance(content, str):
                ok, cand = check_user_text(content)
                if ok:
                    state["readable"] = True
                    if not state["first"] and cand:
                        state["first"] = cand
            elif isinstance(content, list):
                texts = []
                has_img = False
                for b in content:
                    if not isinstance(b, dict):
                        continue
                    bt = b.get("type")
                    if bt == "image":
                        has_img = True
                    elif bt == "text" and isinstance(b.get("text"), str):
                        texts.append(b["text"])
                if has_img:
                    state["readable"] = True
                if texts:
                    ok, cand = check_user_text("\n".join(texts))
                    if ok:
                        state["readable"] = True
                        if not state["first"] and cand:
                            state["first"] = cand

    def last_turn(path, size, mtime):
        # 最后一条对话的时间。关掉、重开会话或空闲压缩时 CLI 会补写内容，文件修改时间跟着变新，不等于聊过
        span = 262144
        try:
            with open(path, "rb") as fh:
                while True:
                    fh.seek(max(0, size - span))
                    for raw in reversed(fh.read(span).splitlines()):
                        if b'"timestamp"' not in raw or not (b'"user"' in raw or b'"assistant"' in raw):
                            continue
                        try:
                            rec = json.loads(raw)
                        except ValueError:
                            continue
                        if rec.get("type") in ("user", "assistant") and not synthetic(rec):
                            return min(mtime, calendar.timegm(time.strptime(rec["timestamp"][:19], "%Y-%m-%dT%H:%M:%S")))
                    if span >= size or span >= 4194304:
                        return mtime
                    span *= 4
        except (OSError, ValueError, KeyError, TypeError, AttributeError):
            return mtime

    def by_last_turn(ranked):
        # 由近到远逐个给出。最后一条对话不会晚于文件修改时间，所以只在修改时间比手上最近的还新时才去读
        queue = []
        for sid, (mtime, size, path) in ranked:
            while queue and -queue[0][0] >= mtime:
                at, *rest = heapq.heappop(queue)
                yield (-at, *rest)
            heapq.heappush(queue, (-last_turn(path, size, mtime), sid, size, path))
        while queue:
            at, *rest = heapq.heappop(queue)
            yield (-at, *rest)

    for idx, cwd in enumerate(ws_norm):
        dirs = []
        for p in (cwd, ws_real[idx]):
            d = os.path.join(base, "projects", enc(p))
            if os.path.isdir(d) and d not in dirs:
                dirs.append(d)
        cands = {}
        for d in dirs:
            try:
                for entry in os.scandir(d):
                    if not entry.name.endswith(".jsonl") or entry.name.startswith("agent-") or not entry.is_file():
                        continue
                    sid = entry.name[:-6]
                    try:
                        st = entry.stat()
                    except OSError:
                        continue
                    if st.st_size <= 0:
                        continue
                    prev = cands.get(sid)
                    if prev is None or st.st_mtime > prev[0]:
                        cands[sid] = (st.st_mtime, st.st_size, entry.path)
            except OSError:
                continue
        ranked = sorted(cands.items(), key=lambda kv: kv[1][0], reverse=True)
        found = 0
        has_more = False
        for at, sid, size, path in by_last_turn(ranked[:scan_max]):
            state = {"readable": False, "custom_title": "", "ai_title": "", "first": "", "seen_turn": False, "subagent": False}
            try:
                with open(path, "rb") as fh:
                    read_bytes = 0
                    for raw in fh:
                        read_bytes += len(raw)
                        need_parse = (
                            b'"user"' in raw
                            or b'"assistant"' in raw
                            or b'"ai-title"' in raw
                            or b'"custom-title"' in raw
                            or (not state["seen_turn"] and (b'"isSidechain"' in raw or b'"agentId"' in raw))
                        )
                        if need_parse:
                            try:
                                rec = json.loads(raw)
                            except Exception:
                                rec = None
                            if isinstance(rec, dict):
                                inspect_cc_record(rec, state)
                                if state["subagent"]:
                                    break
                        if state["readable"] and state["first"] and read_bytes >= 8192:
                            break
                        if read_bytes >= 131072:
                            break
                    if not state["subagent"] and size > read_bytes:
                        max_scan = 64 * 1024 * 1024
                        if size - read_bytes > max_scan:
                            fh.seek(size - max_scan)
                            fh.readline()
                        carry = b""
                        while True:
                            chunk = fh.read(524288)
                            if not chunk:
                                break
                            buf = carry + chunk
                            nl = buf.rfind(b"\n")
                            if nl < 0:
                                carry = buf if len(buf) <= 262144 else b""
                                continue
                            body = buf[:nl + 1]
                            carry = buf[nl + 1:]
                            want_all = not state["readable"]
                            if want_all or b'"ai-title"' in body or b'"custom-title"' in body:
                                for raw in body.splitlines():
                                    if want_all:
                                        if not (b'"user"' in raw or b'"assistant"' in raw or b'"ai-title"' in raw or b'"custom-title"' in raw):
                                            continue
                                    else:
                                        if not (b'"ai-title"' in raw or b'"custom-title"' in raw):
                                            continue
                                    try:
                                        rec = json.loads(raw)
                                    except Exception:
                                        continue
                                    if isinstance(rec, dict):
                                        inspect_cc_record(rec, state)
                        if carry and ((not state["readable"]) or b'"ai-title"' in carry or b'"custom-title"' in carry):
                            try:
                                rec = json.loads(carry)
                            except Exception:
                                rec = None
                            if isinstance(rec, dict):
                                inspect_cc_record(rec, state)
            except OSError:
                continue
            if state["subagent"] or not state["readable"]:
                continue
            if found >= limit:
                has_more = True
                break
            title = (state["custom_title"] or state["ai_title"] or state["first"]).replace("\t", " ").replace("\r", " ").replace("\n", " ").strip()
            print("I\t{}\tclaudeCode\t{}\t{}\t{}\t{}\t{}".format(idx, sid, size, int(at), cwd, title))
            found += 1
        if not has_more and len(ranked) > scan_max and found >= limit:
            has_more = True
        if has_more:
            print("M\t{}\tclaudeCode".format(idx))

if "codex" in adapters and ws_norm:
    # 一次扫描供同一批目录复用，只读标准日期目录下的 rollout，不跟随链接。
    root = os.path.join(os.environ.get("CODEX_HOME") or os.path.expanduser("~/.codex"), "sessions")
    def codex_files(folder, depth):
        try:
            with os.scandir(folder) as entries:
                for f in entries:
                    if depth < 3:
                        if f.is_dir(follow_symlinks=False) and len(f.name) == (4 if depth == 0 else 2) and f.name.isdigit():
                            yield from codex_files(f.path, depth + 1)
                    elif f.is_file(follow_symlinks=False):
                        match = re.fullmatch(r"rollout-[A-Za-z0-9_-]+-([0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12})\.jsonl", f.name)
                        if match:
                            stat = f.stat(follow_symlinks=False)
                            yield (stat.st_mtime, stat.st_size, match.group(1), f.path)
        except OSError:
            return
    counts = [0] * len(ws_norm)
    by_dir = {}
    for idx, path in enumerate(ws_norm):
        for key in (path,ws_real[idx]):
            by_dir.setdefault(key, set()).add(idx)
    skip = ("<environment_context", "<user_instructions", "<permissions", "<collaboration_mode", "<skills_instructions", '# AGENTS.md', "<INSTRUCTIONS", "<user_shell_command", "<turn_aborted", "<skill>", "<app_context>", "<developer_instructions>")
    for mtime, size, sid, filename in heapq.nlargest(max(512, limit * 12), codex_files(root, 0)):
        if all(n > limit for n in counts):
            break
        try:
            with open(filename, "rb") as source:
                header = json.loads(source.readline(1024*1024))
                meta = header["payload"]
                if header["type"] != "session_meta" or meta["id"] != sid or meta.get("source") not in ("cli","vscode","appServer","app_server") or meta.get("parent_thread_id"):
                    continue
                cwd = norm_path(meta["cwd"])
                targets = [i for i in by_dir.get(cwd, ()) if counts[i] <= limit]
                if not targets:
                    continue
                title = ""
                for line in source.read(1024*1024).splitlines():
                    if b'response_item' not in line or b'"user"' not in line:
                        continue
                    rec = json.loads(line)
                    msg = rec.get("payload") or {}
                    if rec.get("type") != "response_item" or msg.get("type") != "message" or msg.get("role") != "user":
                        continue
                    content = msg.get("content") or []
                    text = " ".join(b.get("text","") for b in content if b.get("type") in ("input_text","text")).strip()
                    if text.startswith(skip):
                        continue
                    title = " ".join(text.split())[:120]
                    if not title and any(b.get("type")=="input_image" for b in content):
                        title = "[图片]"
                    if title:
                        break
                if not title:
                    continue
                for idx in targets:
                    counts[idx] += 1
                    if counts[idx] > limit:
                        print("M\t{}\tcodex".format(idx))
                    else:
                        print("I\t{}\tcodex\t{}\t{}\t{}\t{}\t{}".format(idx,sid,size,int(mtime),cwd.replace("\t"," "),title))
        except (OSError, ValueError, KeyError, TypeError, AttributeError):
            continue

if "agy" in adapters and ws_norm:
    root = os.path.join(os.path.expanduser("~"), ".gemini", "antigravity-cli")
    brain = os.path.join(root, "brain")
    db_path = os.path.join(root, "conversation_summaries.db")
    brain_ids = set()
    if os.path.isdir(brain):
        try:
            for e in os.scandir(brain):
                if e.is_dir():
                    brain_ids.add(e.name)
        except OSError:
            pass

    if brain_ids and os.path.isfile(db_path):
        real_cache = {}
        def get_real(p):
            r = real_cache.get(p)
            if r is None:
                try:
                    r = norm_path(os.path.realpath(p))
                except OSError:
                    r = p
                real_cache[p] = r
            return r

        def uri_to_path(uri):
            if not isinstance(uri, str) or not uri.startswith("file://"):
                return ""
            rest = uri[7:]
            if rest.startswith("localhost/"):
                rest = rest[9:]
            return norm_path(unquote(rest)) if rest.startswith("/") else ""

        def agy_request_text(raw):
            if not isinstance(raw, str):
                return ""
            i = raw.find("<USER_REQUEST>")
            if i >= 0:
                j = raw.find("</USER_REQUEST>", i + 14)
                if j >= 0:
                    return raw[i + 14:j].strip()
            return raw.strip()

        def agy_first_line(text):
            for ln in text.splitlines():
                s = ln.strip()
                if s:
                    return s[:120]
            return ""

        def check_agy_transcript(path, need_title):
            has_user = False
            fallback = ""
            first_seen = False
            try:
                with open(path, "rb") as fh:
                    read_bytes = 0
                    for raw in fh:
                        read_bytes += len(raw)
                        if first_seen and b'"USER_INPUT"' not in raw:
                            if read_bytes >= 131072:
                                break
                            continue
                        try:
                            rec = json.loads(raw)
                        except Exception:
                            continue
                        if not isinstance(rec, dict):
                            continue
                        t = rec.get("type")
                        if not first_seen:
                            first_seen = True
                            if t == "SYSTEM_MESSAGE" or (isinstance(rec.get("sender"), str) and rec.get("sender").strip()):
                                return False, ""
                        if t == "USER_INPUT":
                            if rec.get("source") == "SYSTEM":
                                continue
                            req = agy_request_text(rec.get("content"))
                            media = rec.get("media")
                            if req or (isinstance(media, list) and len(media) > 0):
                                has_user = True
                                if need_title and not fallback and req:
                                    fallback = agy_first_line(req)
                        if has_user and (not need_title or fallback or read_bytes >= 32768):
                            break
                        if read_bytes >= 131072:
                            break
            except OSError:
                return False, ""
            return has_user, fallback

        target_map = {}
        for idx in range(len(ws_norm)):
            for p in (ws_norm[idx], ws_real[idx]):
                target_map.setdefault(p, []).append(idx)

        collected = [[] for _ in ws_norm]
        has_more = [False for _ in ws_norm]
        remaining_ws = len(ws_norm)
        db_uri = "file:" + quote(db_path, safe="/")
        con = None
        for q in ("?mode=ro", "?mode=ro&immutable=1"):
            try:
                con = sqlite3.connect(db_uri + q, uri=True, timeout=2.0)
                subagents = set()
                try:
                    for (cid,) in con.execute("SELECT conversation_id FROM conversation_parents").fetchall():
                        if isinstance(cid, str) and cid:
                            subagents.add(cid)
                except Exception:
                    pass
                cols = {r[1] for r in con.execute("PRAGMA table_info(conversation_summaries)").fetchall()}
                depth_col = "nesting_depth" if "nesting_depth" in cols else "0"
                agent_col = "agent_name" if "agent_name" in cols else "''"
                cur = con.execute(
                    "SELECT conversation_id, title, workspace_uris, parent_conversation_id, {}, {} FROM conversation_summaries ORDER BY last_modified_time DESC".format(depth_col, agent_col)
                )
                for cid, title, uris, parent, depth, agent_name in cur:
                    if remaining_ws == 0:
                        break
                    if not isinstance(cid, str) or cid not in brain_ids or cid in subagents or not uris:
                        continue
                    if (
                        (isinstance(parent, str) and bool(parent.strip()))
                        or (isinstance(depth, (int, float)) and depth > 0)
                        or (isinstance(agent_name, str) and bool(agent_name.strip()))
                    ):
                        continue
                    try:
                        arr = json.loads(uris)
                    except Exception:
                        continue
                    if not isinstance(arr, list):
                        continue
                    matched = {}
                    for u in arr:
                        p = uri_to_path(u)
                        if not p:
                            continue
                        hits = target_map.get(p) or target_map.get(get_real(p))
                        if hits:
                            for idx in hits:
                                if not has_more[idx] and idx not in matched:
                                    matched[idx] = p
                    if not matched:
                        continue
                    tf = os.path.join(brain, cid, ".system_generated", "logs", "transcript.jsonl")
                    try:
                        st = os.stat(tf)
                    except OSError:
                        continue
                    if st.st_size <= 0:
                        continue
                    db_title = title.strip() if isinstance(title, str) else ""
                    ok, fallback = check_agy_transcript(tf, not db_title)
                    if not ok:
                        continue
                    final_title = (db_title or fallback).replace("\t", " ").replace("\r", " ").replace("\n", " ").strip()
                    for idx, mcwd in matched.items():
                        if len(collected[idx]) >= limit:
                            if not has_more[idx]:
                                has_more[idx] = True
                                remaining_ws -= 1
                        else:
                            collected[idx].append((st.st_mtime, st.st_size, cid, mcwd.replace("\t", " ").replace("\r", " ").replace("\n", " ").strip(), final_title))
                break
            except Exception:
                if con is not None:
                    try:
                        con.close()
                    except Exception:
                        pass
                    con = None
        if con is not None:
            try:
                con.close()
            except Exception:
                pass

        for idx, rows in enumerate(collected):
            rows.sort(key=lambda x: x[0], reverse=True)
            for mtime, size, cid, mcwd_clean, title in rows:
                print("I\t{}\tagy\t{}\t{}\t{}\t{}\t{}".format(idx, cid, size, int(mtime), mcwd_clean, title))
            if has_more[idx]:
                print("M\t{}\tagy".format(idx))
"#;
/// 远端不按目录筛选时扫描最近 `agy` 顶层主会话（草稿态历史选择器用）：只读非凭据 `conversation_summaries.db` 与 `brain/*/transcript.jsonl`。
const agyUnfilteredHistoryPy: &str = r#"import json, os, sqlite3, sys
from urllib.parse import quote, unquote

limit = max(1, min(100, int(sys.argv[1])))
scan_max = min(max(limit * 4, 40), 240)
root = os.path.join(os.path.expanduser("~"), ".gemini", "antigravity-cli")
brain = os.path.join(root, "brain")
db_path = os.path.join(root, "conversation_summaries.db")

def norm_path(p):
    if not p:
        return ""
    s = p.rstrip("/")
    return s if s else "/"

def uri_to_path(uri):
    if not isinstance(uri, str) or not uri.startswith("file://"):
        return ""
    rest = uri[7:]
    if rest.startswith("localhost/"):
        rest = rest[9:]
    return norm_path(unquote(rest)) if rest.startswith("/") else ""

def match_uris(raw):
    if not raw:
        return []
    try:
        arr = json.loads(raw)
    except Exception:
        return []
    if not isinstance(arr, list):
        return []
    out = []
    for u in arr:
        p = uri_to_path(u)
        if p:
            out.append(p)
    return out

def agy_request_text(raw):
    if not isinstance(raw, str):
        return ""
    i = raw.find("<USER_REQUEST>")
    if i >= 0:
        j = raw.find("</USER_REQUEST>", i + 14)
        if j >= 0:
            return raw[i + 14:j].strip()
    return raw.strip()

def first_line(text):
    for ln in text.splitlines():
        s = ln.strip()
        if s:
            return s[:120]
    return ""

def check_transcript(path, need_title):
    has_user = False
    fallback = ""
    first_seen = False
    try:
        with open(path, "rb") as fh:
            read_bytes = 0
            for raw in fh:
                read_bytes += len(raw)
                if first_seen and b'"USER_INPUT"' not in raw:
                    if read_bytes >= 131072:
                        break
                    continue
                try:
                    rec = json.loads(raw)
                except Exception:
                    continue
                if not isinstance(rec, dict):
                    continue
                t = rec.get("type")
                if not first_seen:
                    first_seen = True
                    if t == "SYSTEM_MESSAGE" or (isinstance(rec.get("sender"), str) and rec.get("sender").strip()):
                        return False, ""
                if t == "USER_INPUT":
                    if rec.get("source") == "SYSTEM":
                        continue
                    req = agy_request_text(rec.get("content"))
                    media = rec.get("media")
                    if req or (isinstance(media, list) and len(media) > 0):
                        has_user = True
                        if need_title and not fallback and req:
                            fallback = first_line(req)
                if has_user and (not need_title or fallback or read_bytes >= 32768):
                    break
                if read_bytes >= 131072:
                    break
    except OSError:
        return False, ""
    return has_user, fallback

meta = {}
subagents = set()
if os.path.isfile(db_path):
    db_uri = "file:" + quote(db_path, safe="/")
    con = None
    for q in ("?mode=ro", "?mode=ro&immutable=1"):
        try:
            con = sqlite3.connect(db_uri + q, uri=True, timeout=2.0)
            cols = {r[1] for r in con.execute("PRAGMA table_info(conversation_summaries)").fetchall()}
            depth_col = "nesting_depth" if "nesting_depth" in cols else "0"
            agent_col = "agent_name" if "agent_name" in cols else "''"
            rows = con.execute(
                "SELECT conversation_id, title, workspace_uris, parent_conversation_id, {}, {} FROM conversation_summaries".format(depth_col, agent_col)
            ).fetchall()
            for cid, title, uris, parent, depth, agent_name in rows:
                if not isinstance(cid, str) or not cid:
                    continue
                if (
                    (isinstance(parent, str) and bool(parent.strip()))
                    or (isinstance(depth, (int, float)) and depth > 0)
                    or (isinstance(agent_name, str) and bool(agent_name.strip()))
                ):
                    subagents.add(cid)
                    continue
                meta[cid] = (title.strip() if isinstance(title, str) else "", match_uris(uris))
            try:
                for (cid,) in con.execute("SELECT conversation_id FROM conversation_parents").fetchall():
                    if isinstance(cid, str) and cid:
                        subagents.add(cid)
                        meta.pop(cid, None)
            except Exception:
                pass
            break
        except Exception:
            if con is not None:
                try:
                    con.close()
                except Exception:
                    pass
                con = None
    if con is not None:
        try:
            con.close()
        except Exception:
            pass

cands = []
if os.path.isdir(brain):
    try:
        for entry in os.scandir(brain):
            if not entry.is_dir() or entry.name in subagents:
                continue
            tf = os.path.join(entry.path, ".system_generated", "logs", "transcript.jsonl")
            try:
                st = os.stat(tf)
            except OSError:
                continue
            if st.st_size <= 0:
                continue
            info = meta.get(entry.name)
            title = info[0] if info else ""
            mcwd = info[1][0] if info and info[1] else ""
            cands.append((st.st_mtime, st.st_size, entry.name, tf, title, mcwd))
    except OSError:
        pass

cands.sort(key=lambda x: x[0], reverse=True)
out_count = 0
has_more = False
for mtime, size, cid, tf, db_title, mcwd in cands[:scan_max]:
    ok, fallback = check_transcript(tf, not db_title)
    if not ok:
        continue
    if out_count >= limit:
        has_more = True
        break
    title = (db_title or fallback).replace("\t", " ").replace("\r", " ").replace("\n", " ").strip()
    mcwd_clean = mcwd.replace("\t", " ").replace("\r", " ").replace("\n", " ").strip()
    print("{}\t{}\t{}\t{}\t{}".format(cid, size, int(mtime), mcwd_clean, title))
    out_count += 1
if not has_more and len(cands) > scan_max and out_count >= limit:
    has_more = True
if has_more:
    print("__MORE__\t1")
"#;
/// 续接占位：同一会话正在续接时（如连点两次「打开终端」）后到的直接 409，占位随 `ccCreate` 结束释放。
struct ResumeSlot<'a> {
    hub: &'a RemoteHub,
    key: String,
}

impl<'a> ResumeSlot<'a> {
    fn take(hub: &'a RemoteHub, hostId: &str, resume: &str) -> Result<Self, RemoteError> {
        // 按索引条目的会话号占位：同一条会话一处用 `sessionId`、一处用 `lastSessionId` 续接时也算同一个
        let indexed = hub
            .ccIndex
            .cached()?
            .iter()
            .find(|s| s.hostId == hostId && (s.sessionId == resume || s.lastSessionId.as_deref() == Some(resume)))
            .map(|s| s.sessionId.clone());
        let key = format!("{hostId}/{}", indexed.as_deref().unwrap_or(resume));
        if !hub.ccResuming.lock().insert(key.clone()) {
            return Err(RemoteError::new(409, Some("CC_SESSION_OPEN"), "这个会话正在续接，请稍候"));
        }
        Ok(Self { hub, key })
    }
}

impl Drop for ResumeSlot<'_> {
    fn drop(&mut self) {
        self.hub.ccResuming.lock().remove(&self.key);
    }
}

/// 新建终端的缺省尺寸（之后由右栏终端视图按实际大小调整）。
const defaultCols: u16 = 120;
const defaultRows: u16 = 36;

#[derive(Default, Serialize, Deserialize)]
struct IndexFile {
    #[serde(default)]
    sessions: Vec<CcSession>,
}

pub(crate) struct CcIndex {
    dir: PathBuf,
    /// 串行化读改写；内容另在内存里缓存一份。
    cache: Mutex<Option<Vec<CcSession>>>,
}

fn nowMs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn notFound() -> RemoteError {
    RemoteError::notFound("CC_SESSION_NOT_FOUND", "中栏会话不存在")
}

fn cleanTitle(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(titleMax).collect::<String>().trim().to_owned()
}

pub(crate) fn validCwd(cwd: &str) -> bool {
    cwd.starts_with('/') && cwd.len() < 1024 && !cwd.chars().any(char::is_control)
}

impl CcIndex {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self { dir, cache: Mutex::new(None) }
    }

    fn cached(&self) -> Result<MappedMutexGuard<'_, Vec<CcSession>>, RemoteError> {
        let mut cache = self.cache.lock();
        if cache.is_none() {
            let file: IndexFile = readJson(&self.dir, fileName)?;
            // 终端编号只在本次运行内有效
            *cache = Some(file.sessions.into_iter().map(|s| CcSession { terminalId: None, ..s }).collect());
        }
        Ok(MutexGuard::map(cache, |value| value.as_mut().expect("loaded")))
    }

    fn with<T>(&self, change: impl FnOnce(&mut Vec<CcSession>) -> T) -> Result<T, RemoteError> {
        let mut cache = self.cached()?;
        let mut list = cache.clone();
        let out = change(&mut list);
        if list != *cache {
            list.sort_by_key(|s| std::cmp::Reverse(s.updatedAt));
            list.truncate(sessionsMax);
            let persisted = list.iter().map(|s| CcSession { terminalId: None, ..s.clone() }).collect();
            let bytes = serde_json::to_vec_pretty(&IndexFile { sessions: persisted }).map_err(|_| RemoteError::new(500, None, "写入中栏会话索引失败"))?;
            writeBytes(&self.dir, fileName, &bytes)?;
            // 落盘成功才替换缓存，写入失败时读者仍看到上一个完整版本。
            *cache = list;
        }
        Ok(out)
    }
}

impl RemoteHub {
    /// 索引里的会话，各自认领当前接入的终端：已记的终端还在就沿用，否则按 tmux 会话名在本机已打开的终端里找。
    fn claimTerminals(&self, list: &mut [CcSession]) {
        let mut byHost = HashMap::new();
        for item in list.iter_mut() {
            let existing = item.terminalId.as_deref().and_then(|id| self.terminals.find(id)).filter(|t| t.status() != TerminalStatus::Ended);
            let term = match existing {
                Some(t) => Some(t),
                None => {
                    item.terminalId = item.tmuxSession.as_deref().and_then(|name| {
                        byHost
                            .entry(item.hostId.as_str())
                            .or_insert_with(|| self.terminals.sessionTerminals(&item.hostId))
                            .get(name)
                            .cloned()
                    });
                    item.terminalId.as_deref().and_then(|id| self.terminals.find(id))
                }
            };
            if let Some(term) = term
                && !item.title.is_empty()
            {
                term.setSessionTitle(&item.title);
            }
        }
    }

    /// 终端里的 CLI 定位到会话 `sid` 的会话记录时核对索引（设计 harnessTermViewDesign §6.2）：认领这个终端的条目原本是
    /// 别的会话（`/clear`、`/new`、`/resume` 换了会话）时拆开——终端与受管 tmux 会话交给 `sid` 的条目（索引里已有就沿用，
    /// 否则新起一条），原条目留作已结束的历史（没有对话的由左栏按 `hasHistory` 隐藏）。`agy` 新建后首条消息生成的真实 UUID 只是补上
    /// `lastSessionId`，不算换会话。拆分先于 [`Terminal::setAgentSession`]，前端据此重读索引时已是新状态。
    pub(crate) fn ccFollowTranscript(&self, term: &Terminal, sid: &str) {
        if !validSessionId(sid) || !matches!(term.agentView().adapter, Adapter::ClaudeCode | Adapter::Agy | Adapter::Codex) {
            return;
        }
        // Codex 或 agy 新建（启动时没有会话 id）且这个终端还没采纳过任何会话：索引号是本机生成的，首条消息定位到的真实 UUID 只是补上；
        // 接回与续接带着已知会话 id，那时定位到别的会话就是换了会话
        let firstAdopt = term.agentSession().is_none() && term.ctx().sessionId.is_none();
        let switched = self.ccIndex.with(|list| {
            self.claimTerminals(list);
            let Some(at) = list.iter().position(|s| s.terminalId.as_deref() == Some(term.terminalId())) else { return false };
            if list[at].adapter != term.agentView().adapter {
                return false;
            }
            let owner = &mut list[at];
            if owner.lastSessionId.as_deref().unwrap_or(&owner.sessionId) == sid {
                return false;
            }
            if matches!(owner.adapter, Adapter::Agy | Adapter::Codex) && owner.lastSessionId.is_none() && firstAdopt {
                owner.lastSessionId = Some(sid.to_owned());
                return false;
            }
            let now = nowMs();
            let terminalId = owner.terminalId.take();
            let tmuxSession = owner.tmuxSession.take();
            let template = owner.clone();
            match list.iter_mut().find(|s| s.sessionId == sid || s.lastSessionId.as_deref() == Some(sid)) {
                // ACT: 那个会话还接着别的终端（两个 CLI 开着同一会话）时不抢它的终端，这个终端只从索引放开，可在草稿态重新接入
                Some(existing) if existing.terminalId.is_some() || existing.hostId != template.hostId || existing.adapter != template.adapter => {}
                // 换回索引里已有的会话（`/resume`，含旧版本把它记成 `lastSessionId` 的原条目）：沿用那一条，只接上终端
                Some(existing) => {
                    if existing.sessionId == sid {
                        existing.lastSessionId = None;
                    }
                    existing.terminalId = terminalId;
                    existing.tmuxSession = tmuxSession;
                    existing.updatedAt = now;
                }
                None => list.push(CcSession {
                    sessionId: sid.to_owned(),
                    tmuxSession,
                    terminalId,
                    title: String::new(),
                    lastSessionId: None,
                    hasHistory: None,
                    createdAt: now,
                    updatedAt: now,
                    ..template
                }),
            }
            true
        });
        if matches!(switched, Ok(true)) {
            term.clearSessionTitle();
        }
        term.setAgentSession(sid);
    }

    /// `GET /cc/sessions`：全部中栏 CC 会话（新的在前）；标题跟随会话记录的 `ai-title` 由前端回写。
    pub fn ccSessions(&self) -> Result<CcSessionList, RemoteError> {
        // 终端编号仅本次运行有效，查询时在返回值上认领，不触发索引落盘。
        let mut sessions = self.ccIndex.cached()?.clone();
        self.claimTerminals(&mut sessions);
        Ok(CcSessionList { sessions })
    }

    /// 按受管 tmux 会话名反查索引里的 CC 会话（Coda 重启自动接回时直接透传已知 `sessionId` 与 `cwd`，省去 4 轮进程探测）。
    pub(crate) fn ccSessionByTmux(&self, hostId: &str, tmuxSession: &str) -> Option<CcSession> {
        self.ccIndex
            .cached()
            .ok()?
            .iter()
            .find(|s| s.hostId == hostId && s.tmuxSession.as_deref() == Some(tmuxSession))
            .cloned()
    }

    /// 按受管 tmux 会话名取索引里已记录的非占位会话标题（供后台受管会话标签展示，零额外 SSH）。
    pub(crate) fn ccTitleByTmux(&self, hostId: &str, tmuxSession: &str) -> Option<String> {
        self.ccIndex
            .cached()
            .ok()?
            .iter()
            .find(|s| s.hostId == hostId && s.tmuxSession.as_deref() == Some(tmuxSession))
            .filter(|s| !super::terminal::isDefaultTitle(&s.title))
            .map(|s| s.title.clone())
    }

    /// 索引里的一项（带上当前接入的终端）。
    pub(crate) fn ccSession(&self, sessionId: &str) -> Result<CcSession, RemoteError> {
        let mut item = self.ccIndex.cached()?.iter().find(|s| s.sessionId == sessionId).cloned().ok_or_else(notFound)?;
        self.claimTerminals(std::slice::from_mut(&mut item));
        Ok(item)
    }

    /// `POST /cc/sessions`：在远端新开受管 tmux 终端运行 CC、Codex（新建 / `resume`）或 `agy`（新建 / `--conversation`，可带 `--model` / `--effort`），登记索引。
    /// 续接索引里已有的会话（含它的 `lastSessionId`）时换掉原条目，沿用标题、创建时间与所属工程，左栏仍是同一个会话。
    pub async fn ccCreate(self: &Arc<Self>, request: CcCreate) -> Result<CcSession, RemoteError> {
        let adapter = request.adapter;
        let launch = match adapter {
            Adapter::ClaudeCode => Launch::ClaudeCode,
            Adapter::Agy => Launch::Agy,
            Adapter::Codex => Launch::Codex,
            _ => return Err(RemoteError::bad("中栏会话只支持 Claude Code、Codex 与 Antigravity")),
        };
        let cwd = request.cwd.trim().to_owned();
        if !validCwd(&cwd) {
            return Err(RemoteError::bad("远端目录须是绝对路径"));
        }
        if request.resume.as_deref().is_some_and(|id| !validSessionId(id)) {
            return Err(RemoteError::bad("要续接的会话标识无效"));
        }
        self.hosts.get(&request.hostId).await?;
        let _resuming = match request.resume.as_deref() {
            Some(resume) => {
                if adapter == Adapter::Codex && super::transcript::locateCodexBySession(self, &request.hostId, resume, Some(&cwd)).await.is_none() {
                    return Err(RemoteError::bad("该目录没有匹配的远端 Codex 会话记录"));
                }
                if self.ccIndex.cached()?.iter().any(|s| {
                    (s.sessionId == resume || s.lastSessionId.as_deref() == Some(resume))
                        && (s.hostId != request.hostId || s.adapter != adapter)
                }) {
                    return Err(RemoteError::bad("这个会话标识已归属其他主机或内核"));
                }
                let slot = ResumeSlot::take(self, &request.hostId, resume)?;
                self.ccCheckResumable(&request.hostId, resume).await?;
                Some(slot)
            }
            None => None,
        };
        let open = OpenTerminal {
            hostId: request.hostId.clone(),
            launch,
            persistence: Persistence::Tmux,
            cwd: Some(cwd.clone()),
            cols: request.cols.unwrap_or(defaultCols),
            rows: request.rows.unwrap_or(defaultRows),
            title: None,
            attachSession: None,
            resumeSession: request.resume.clone(),
            model: request.model.clone(),
            effort: request.effort.clone(),
        };
        let view = self.openTerminalAs(open, OpenedBy::Human).await?;
        let term = self.terminals.get(&view.terminalId)?;
        let sessionId = match adapter {
            Adapter::ClaudeCode => term.ctx().sessionId.clone().ok_or_else(|| RemoteError::new(500, None, "新终端没有会话标识"))?,
            // Codex 和 agy 在首条消息落盘后通过 lastSessionId 认领真实 UUID。
            Adapter::Agy | Adapter::Codex => term.ctx().sessionId.clone().unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            _ => unreachable!(),
        };
        let now = nowMs();
        let _binding = term.ctx().locateLock.lock().await;
        let initialThread = (adapter == Adapter::Codex && request.resume.is_none()).then(|| term.agentSession()).flatten();
        let mut session = CcSession {
            sessionId,
            adapter,
            hostId: request.hostId,
            cwd,
            tmuxSession: term.tmux().map(|b| b.sessionName.clone()),
            terminalId: Some(view.terminalId),
            title: String::new(),
            project: request.project.filter(|p| !p.trim().is_empty()),
            model: request.model.map(|m| m.trim().to_owned()).filter(|m| !m.is_empty()),
            effort: request.effort.map(|e| e.trim().to_owned()).filter(|e| !e.is_empty()),
            lastSessionId: initialThread,
            hasHistory: Some(request.resume.is_some()),
            createdAt: now,
            updatedAt: now,
        };
        let id = session.sessionId.clone();
        session = self.ccIndex.with(move |list| {
            let resumed = |s: &CcSession| s.sessionId == id || s.lastSessionId.as_deref() == Some(id.as_str());
            if let Some(previous) = list.iter().find(|s| resumed(s)) {
                session.title = previous.title.clone();
                session.createdAt = previous.createdAt;
                if session.project.is_none() {
                    session.project = previous.project.clone();
                }
                if previous.hasHistory == Some(true) {
                    session.hasHistory = Some(true);
                }
            }
            list.retain(|s| !resumed(s));
            list.push(session.clone());
            session
        })?;
        if !session.title.is_empty() {
            term.setSessionTitle(&session.title);
        }
        Ok(session)
    }

    /// 续接前核对原会话已经结束：还在跑时另开 `--resume` 会让两个 CC 同时写同一份会话记录，原来的受管 tmux 会话也会成为
    /// 接不回、删不掉的孤儿。终端仍接着返回 `CC_SESSION_OPEN`；Coda 重启后还没接回、但远端受管会话仍在（会话命令即 CC，
    /// 程序退出会话就结束）返回 `CC_SESSION_ALIVE`。远端状态暂时查不到时照常续接（打开终端本身会报连接错误）。
    async fn ccCheckResumable(&self, hostId: &str, resume: &str) -> Result<(), RemoteError> {
        let previous = self.ccIndex.cached()?.iter()
            .find(|s| s.hostId == hostId && (s.sessionId == resume || s.lastSessionId.as_deref() == Some(resume)))
            .cloned();
        let Some(mut previous) = previous else { return Ok(()) };
        self.claimTerminals(std::slice::from_mut(&mut previous));
        if previous.terminalId.is_some() {
            return Err(RemoteError::new(409, Some("CC_SESSION_OPEN"), "这个会话的终端还开着，直接在中栏接着发消息即可"));
        }
        if let Some(name) = previous.tmuxSession.as_deref()
            && matches!(super::persist::sessionExists(self, hostId, name).await, Ok(true))
        {
            return Err(RemoteError::new(409, Some("CC_SESSION_ALIVE"), "远端这个会话还在运行、还没接回：请在右栏接回它的终端后继续（Coda 刚重启时稍候会自动接回）"));
        }
        Ok(())
    }

    /// 远端已确认这个受管 tmux 会话不在了（CLI 退出或被结束）：清掉索引里的会话名。没有终端却还留着会话名的条目，
    /// 即连接断开、远端可能仍在运行，前端据此区分「连接已断开」与「终端已结束」。
    pub(crate) fn ccTmuxGone(&self, hostId: &str, name: &str) {
        let cleared = self.ccIndex.with(|list| {
            for item in list.iter_mut().filter(|s| s.hostId == hostId && s.tmuxSession.as_deref() == Some(name)) {
                item.tmuxSession = None;
            }
        });
        if let Err(error) = cleared {
            tracing::warn!(error = %error, "清除中栏会话的 tmux 会话名失败");
        }
    }

    /// 终端里的 CLI 开始或结束一轮时记下时间：左栏与手机的会话列表按最近活动排序。
    pub(crate) fn ccTouch(&self, term: &Terminal) {
        self.ccEdit(term, |_| true, |item| item.updatedAt = nowMs());
    }

    /// 接入时还没读到目录的会话补上目录：历史扫描与续接都按目录找会话，留空就续接不上。
    pub(crate) fn ccLearnCwd(&self, term: &Terminal, cwd: &str) {
        self.ccEdit(term, |s| s.cwd.is_empty(), |item| item.cwd = cwd.to_owned());
    }

    /// 改这个终端所属会话的索引条目，不满足 `wanted` 时不动。
    fn ccEdit(&self, term: &Terminal, wanted: impl Fn(&CcSession) -> bool, edit: impl FnOnce(&mut CcSession)) {
        let tmux = term.tmux().map(|b| b.sessionName.clone());
        let adapter = term.agentView().adapter;
        let owns = |s: &CcSession| {
            s.adapter == adapter
                && (s.terminalId.as_deref() == Some(term.terminalId())
                    || (tmux.is_some() && s.hostId == term.hostId() && s.tmuxSession == tmux))
                && wanted(s)
        };
        // 多数终端不在索引里，先查缓存，不为它们复制整份索引
        if !self.ccIndex.cached().is_ok_and(|list| list.iter().any(owns)) {
            return;
        }
        let saved = self.ccIndex.with(|list| {
            if let Some(item) = list.iter_mut().find(|s| owns(s)) {
                edit(item);
            }
        });
        if let Err(error) = saved {
            tracing::warn!(error = %error, "更新远程会话索引失败");
        }
    }

    /// 会话记录里实际回复的模型与索引里记的不是同一个（中途切过）时改记新的：续接与 `/clear` 后的新会话才不会退回启动时的模型。
    /// 只认模型全名；同一模型的别名（`opus`、`opus[1m]`）保持原样，免得丢掉 1M 上下文。
    pub(crate) fn ccLearnModel(&self, sessionId: &str, model: &str) {
        let differs = |s: &CcSession| {
            let saved = s.model.as_deref().unwrap_or_default().split('[').next().unwrap_or_default().to_owned();
            s.sessionId == sessionId && s.adapter == Adapter::ClaudeCode && !saved.is_empty() && !model.contains(&saved)
        };
        if !model.starts_with("claude-") || !self.ccIndex.cached().is_ok_and(|list| list.iter().any(differs)) {
            return;
        }
        let saved = self.ccIndex.with(|list| {
            if let Some(item) = list.iter_mut().find(|s| differs(s)) {
                item.model = Some(model.to_owned());
            }
        });
        if let Err(error) = saved {
            tracing::warn!(error = %error, "记录远程会话当前模型失败");
        }
    }

    /// `PATCH /cc/sessions/:sessionId`：改标题（前端跟随会话记录的 `ai-title` 回写，或用户重命名）。
    pub fn ccPatch(&self, sessionId: &str, patch: CcPatch) -> Result<CcSession, RemoteError> {
        let updated = self
            .ccIndex
            .with(|list| {
                self.claimTerminals(list);
                let item = list.iter_mut().find(|s| s.sessionId == sessionId)?;
                if let Some(title) = patch.title.as_deref().map(cleanTitle).filter(|t| *t != item.title) {
                    item.title = title;
                    item.updatedAt = nowMs();
                }
                if let Some(id) = patch.lastSessionId.as_deref().filter(|id| validSessionId(id)) {
                    item.lastSessionId = (id != item.sessionId).then(|| id.to_owned());
                }
                if patch.ended && item.terminalId.is_none() {
                    item.tmuxSession = None;
                }
                if let Some(hasHistory) = patch.hasHistory {
                    item.hasHistory = Some(hasHistory);
                }
                Some(item.clone())
            })?
            .ok_or_else(notFound)?;
        if !updated.title.is_empty()
            && let Some(tid) = updated.terminalId.as_deref()
            && let Some(term) = self.terminals.find(tid)
        {
            term.setSessionTitle(&updated.title);
        }
        Ok(updated)
    }

    /// `DELETE /cc/sessions/:sessionId[?mode=kill|detach]`：从历史里删掉；`kill` 同时结束远端会话，缺省只断开终端（tmux 会话保留）。
    /// 终端里的 CC 自己退出不会走这里：会话留在索引里，左栏照常列为历史，可读记录、可续接。
    /// `kill` 先结束远端，成功后才从索引删除：主机断线等导致结束失败时条目留着、报错，可稍后再删，不会留下没人管的远端 CC
    /// （主机已从列表删除时照常删除条目）。断开终端只是本机动作，失败也照常删除。
    pub async fn ccDelete(&self, sessionId: &str, mode: Option<CloseMode>) -> Result<(), RemoteError> {
        let session = self.ccSession(sessionId)?;
        let killed = match (session.terminalId, mode) {
            (Some(terminalId), Some(CloseMode::Kill)) => self.closeTerminal(&terminalId, Some(CloseMode::Kill)).await,
            (None, Some(CloseMode::Kill)) => match session.tmuxSession {
                Some(name) => self.killSession(&session.hostId, &name).await,
                None => Ok(()),
            },
            (Some(terminalId), _) => {
                let _ = self.closeTerminal(&terminalId, Some(CloseMode::Detach)).await;
                Ok(())
            }
            (None, _) => Ok(()),
        };
        if let Err(error) = killed
            && error.code != Some("HOST_NOT_FOUND")
        {
            return Err(error);
        }
        self.ccIndex.with(|list| list.retain(|s| s.sessionId != sessionId))?;
        let latest = session.lastSessionId.as_deref().unwrap_or(sessionId);
        self.convCache.remove(&session.hostId, &[sessionId, latest]);
        Ok(())
    }

    /// `POST /cc/attach`（TV5）：把已打开、正在运行 Claude Code、Codex 或 Antigravity 的终端（手动启动的也行）认作中栏会话。
    pub async fn ccAttach(self: &Arc<Self>, request: CcAttach) -> Result<CcSession, RemoteError> {
        let term = self.terminals.get(&request.terminalId)?;
        let adapter = term.agentView().adapter;
        if !matches!(adapter, Adapter::ClaudeCode | Adapter::Agy | Adapter::Codex) {
            return Err(RemoteError::conflict("NOT_CLAUDE_CODE", "这个终端里没有运行 Claude Code、Codex 或 Antigravity"));
        }
        // 新开的 Codex 在第一次发送之前可能还没有 rollout。先绑定终端，再认领真实线程。
        if let Some(existing) = self.ccSessionOfTerminal(term.terminalId())
            && existing.adapter == adapter
        {
            return Ok(existing);
        }
        let tr = conversationRef(self, &term).await;
        let view = term.view();
        let mut cwd = view.workDir.or(view.cwd).unwrap_or_default();
        // Codex 以会话记录为准；其余在终端的目录还没读到时才去查
        if adapter == Adapter::Codex || cwd.is_empty() {
            if let Some(tr) = &tr
                && let Some(work) = super::transcript::readWorkDir(self, term.hostId(), tr).await
            {
                cwd = work.path;
            } else if adapter == Adapter::Codex
                && let Ok(snap) = super::procTree::snapshot(self, &term).await
                && let Some((Adapter::Codex, proc)) = snap.findAgent()
                && let Some(path) = super::procTree::processCwd(self,term.hostId(),proc.pid).await
            {
                cwd = path;
            }
        }
        if let Some(tr) = &tr {
            cwd = super::transcript::launchDir(tr, &cwd).to_owned();
        }
        let mut seedTitle = if super::terminal::isDefaultTitle(&view.title) {
            String::new()
        } else {
            cleanTitle(&view.title)
        };
        if seedTitle.is_empty()
            && let Some(tr) = &tr
            && let Some(found) = super::transcript::readSessionTitle(self, term.hostId(), tr).await
        {
            seedTitle = cleanTitle(&found);
            if !seedTitle.is_empty() {
                term.setSessionTitle(&seedTitle);
            }
        }
        // 网络读取期间跟踪器可能已采纳真实线程；与首次采纳共用锁，登记前重新核对。
        let _binding = term.ctx().locateLock.lock().await;
        let sessionId = if adapter == Adapter::Codex {
            let visible = super::tracker::codexScreenId(&term);
            let actual = match visible {
                Some(id) => Some(id),
                None => super::tracker::codexProcessThread(self, &term).await,
            };
            actual.ok_or_else(|| RemoteError::notFound(
                "TRANSCRIPT_UNAVAILABLE",
                "未能确认 Codex 线程。请在右栏用 /statusline 将 Session ID 放在首项，或拉宽终端后重新接入",
            ))?
        } else {
            tr.as_ref().map(|tr|sessionIdOf(&tr.path)).filter(|id|validSessionId(id))
                .ok_or_else(super::transcript::transcriptUnavailable)?
        };
        let now = nowMs();
        let session = CcSession {
            sessionId,
            adapter,
            hostId: term.hostId().to_owned(),
            cwd,
            tmuxSession: term.tmux().map(|b| b.sessionName.clone()),
            terminalId: Some(term.terminalId().to_owned()),
            title: seedTitle,
            project: request.project.filter(|p| !p.trim().is_empty()),
            model: None,
            effort: None,
            lastSessionId: None,
            hasHistory: tr.is_none().then_some(false),
            createdAt: now,
            updatedAt: now,
        };
        if term.status() != TerminalStatus::Running || term.agentView().adapter != adapter {
            return Err(RemoteError::conflict("NOT_CLAUDE_CODE", "终端状态已变化，请重新接入"));
        }
        self.ccIndex.with(|list| {
            self.claimTerminals(list);
            if let Some(existing) = list.iter().find(|s| s.terminalId == session.terminalId && s.adapter == adapter) {
                return Ok(existing.clone());
            }
            if list.iter().any(|s| {
                (s.sessionId == session.sessionId || s.lastSessionId.as_deref() == Some(&session.sessionId))
                    && (s.hostId != session.hostId || s.adapter != adapter || s.terminalId.is_some())
            }) {
                return Err(RemoteError::conflict("CC_SESSION_OPEN","会话已归属其他终端或主机"));
            }
            // 原终端手动切核后，旧会话只保留历史，不再跟随新程序的输入。
            for old in list.iter_mut().filter(|s|s.terminalId == session.terminalId) {
                old.terminalId = None;
                old.tmuxSession = None;
            }
            list.retain(|s| s.sessionId != session.sessionId && s.lastSessionId.as_deref() != Some(&session.sessionId));
            list.push(session.clone());
            Ok(session)
        })?
    }

    /// `POST /hosts/:hostId/cc/history`（TV5）：远端最近的 Claude Code（按目录）或 Antigravity（按主机或按目录）有可读历史的主会话。
    pub async fn ccHistory(&self, hostId: &str, cwd: &str) -> Result<CcHistory, RemoteError> {
        self.ccHistoryFor(hostId, cwd, Adapter::ClaudeCode, false, None).await
    }

    pub async fn ccHistoryFor(
        &self,
        hostId: &str,
        cwd: &str,
        adapter: Adapter,
        filterByCwd: bool,
        limit: Option<usize>,
    ) -> Result<CcHistory, RemoteError> {
        let cap = limit.unwrap_or(historyDefault).clamp(1, historyCap);
        match adapter {
            Adapter::ClaudeCode => self.claudeHistory(hostId, cwd, cap).await,
            Adapter::Codex => {
                if !validCwd(cwd) { return Err(RemoteError::bad("远端目录须是绝对路径")); }
                let group = self.tryBatchPythonChunk(hostId,&[cwd.to_owned()],&[adapter],cap).await?
                    .and_then(|mut groups|groups.pop());
                Ok(match group {
                    Some(group) => CcHistory { items: group.items, hasMore: group.hasMore },
                    None => CcHistory { items:Vec::new(), hasMore:false },
                })
            }
            Adapter::Agy => self.agyHistory(hostId, cwd, filterByCwd, cap).await,
            _ => Err(RemoteError::bad("中栏历史会话只支持 Claude Code、Codex 与 Antigravity")),
        }
    }

    /// `POST /hosts/:hostId/cc/history/batch`：按工作区分类批量验证远端可读主会话（单次 SSH 合并多个工作区与内核，
    /// 并根据连接池实时 RTT 与通道余量自适应分批并发）。
    pub async fn ccHistoryBatch(
        self: &Arc<Self>,
        hostId: &str,
        request: CcHistoryBatchRequest,
    ) -> Result<CcHistoryBatch, RemoteError> {
        let started = Instant::now();
        self.hosts.get(hostId).await?;
        let mut workspaces = Vec::new();
        let mut seenWs = HashSet::new();
        for raw in request.workspaces {
            let trimmed = raw.trim().trim_end_matches('/');
            let normalized = if trimmed.is_empty() && raw.trim().starts_with('/') {
                "/".to_owned()
            } else {
                trimmed.to_owned()
            };
            if !validCwd(&normalized) {
                return Err(RemoteError::bad("远端目录须是绝对路径"));
            }
            if seenWs.insert(normalized.clone()) {
                workspaces.push(normalized);
                if workspaces.len() >= maxBatchWorkspaces {
                    break;
                }
            }
        }
        if workspaces.is_empty() {
            return Ok(CcHistoryBatch {
                groups: Vec::new(),
                durationMs: 0,
            });
        }
        let mut adapters = Vec::new();
        let rawAdapters = if request.adapters.is_empty() {
            vec![Adapter::ClaudeCode, Adapter::Agy, Adapter::Codex]
        } else {
            request.adapters
        };
        for adapter in rawAdapters {
            if !matches!(adapter, Adapter::ClaudeCode | Adapter::Agy | Adapter::Codex) {
                return Err(RemoteError::bad("中栏历史会话只支持 Claude Code、Codex 与 Antigravity"));
            }
            if !adapters.contains(&adapter) {
                adapters.push(adapter);
            }
        }
        let limit = request.limit.unwrap_or(historyBatchDefault).clamp(1, historyCap);
        let (concurrency, chunkSize) = self.connections.adaptiveHistoryBudget(hostId);
        let chunks: Vec<Vec<String>> = workspaces
            .chunks(chunkSize.max(1))
            .map(|slice| slice.to_vec())
            .collect();

        let groups = if chunks.len() == 1 {
            self.runBatchChunk(hostId, &chunks[0], &adapters, limit, concurrency).await?
        } else {
            let sem = Arc::new(Semaphore::new(concurrency.max(1)));
            let mut set = JoinSet::new();
            for (chunkIndex, chunk) in chunks.into_iter().enumerate() {
                let hub = self.clone();
                let host = hostId.to_owned();
                let adapterList = adapters.clone();
                let semClone = sem.clone();
                set.spawn(async move {
                    let _permit = semClone
                        .acquire_owned()
                        .await
                        .map_err(|_| RemoteError::new(500, None, "批量扫描任务已取消"))?;
                    let part = hub.runBatchChunk(&host, &chunk, &adapterList, limit, 1).await?;
                    Ok::<(usize, Vec<CcHistoryBatchGroup>), RemoteError>((chunkIndex, part))
                });
            }
            let mut ordered: Vec<(usize, Vec<CcHistoryBatchGroup>)> = Vec::new();
            while let Some(joined) = set.join_next().await {
                let res = joined.map_err(|_| RemoteError::new(500, None, "批量扫描任务异常中止"))??;
                ordered.push(res);
            }
            ordered.sort_by_key(|(idx, _)| *idx);
            ordered.into_iter().flat_map(|(_, part)| part).collect()
        };

        Ok(CcHistoryBatch {
            groups,
            durationMs: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        })
    }

    async fn runBatchChunk(
        self: &Arc<Self>,
        hostId: &str,
        workspaces: &[String],
        adapters: &[Adapter],
        limit: usize,
        fallbackConcurrency: usize,
    ) -> Result<Vec<CcHistoryBatchGroup>, RemoteError> {
        if let Some(groups) = self.tryBatchPythonChunk(hostId, workspaces, adapters, limit).await? {
            return Ok(groups);
        }
        // 远端无 python3 时的兼容路径：按自适应并发度上限并发读取各工作区。
        let sem = Arc::new(Semaphore::new(fallbackConcurrency.max(1)));
        let mut set = JoinSet::new();
        let mut seq = 0usize;
        for cwd in workspaces {
            for &adapter in adapters {
                let order = seq;
                seq += 1;
                let hub = self.clone();
                let host = hostId.to_owned();
                let dir = cwd.clone();
                let semClone = sem.clone();
                set.spawn(async move {
                    let _permit = semClone
                        .acquire_owned()
                        .await
                        .map_err(|_| RemoteError::new(500, None, "批量扫描任务已取消"))?;
                    let hist = match adapter {
                        Adapter::ClaudeCode => hub.claudeHistoryPosix(&host, &dir, limit).await?,
                        Adapter::Agy => CcHistory {
                            items: Vec::new(),
                            hasMore: false,
                        },
                        _ => CcHistory {
                            items: Vec::new(),
                            hasMore: false,
                        },
                    };
                    Ok::<(usize, CcHistoryBatchGroup), RemoteError>((
                        order,
                        CcHistoryBatchGroup {
                            cwd: dir,
                            adapter,
                            items: hist.items,
                            hasMore: hist.hasMore,
                        },
                    ))
                });
            }
        }
        let mut ordered = Vec::with_capacity(seq);
        while let Some(joined) = set.join_next().await {
            ordered.push(joined.map_err(|_| RemoteError::new(500, None, "批量扫描任务异常中止"))??);
        }
        ordered.sort_by_key(|(order, _)| *order);
        Ok(ordered.into_iter().map(|(_, group)| group).collect())
    }

    async fn tryBatchPythonChunk(
        &self,
        hostId: &str,
        workspaces: &[String],
        adapters: &[Adapter],
        limit: usize,
    ) -> Result<Option<Vec<CcHistoryBatchGroup>>, RemoteError> {
        let adapterKey = |adapter: Adapter| -> u8 {
            match adapter {
                Adapter::ClaudeCode => 1,
                Adapter::Agy => 2,
                Adapter::Codex => 3,
                _ => 0,
            }
        };
        let adapterCsv = adapters
            .iter()
            .filter_map(|a| match a {
                Adapter::ClaudeCode => Some("claudeCode"),
                Adapter::Agy => Some("agy"),
                Adapter::Codex => Some("codex"),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(",");
        let quotedWorkspaces = workspaces
            .iter()
            .map(|w| shellQuote(w))
            .collect::<Vec<_>>()
            .join(" ");
        let script = format!(
            "if ! command -v python3 >/dev/null 2>&1; then\n  printf '__NO_PYTHON__\\n'\n  exit 0\nfi\npython3 -c {} {limit} {} {quotedWorkspaces}\nexit 0\n",
            shellQuote(batchHistoryPy),
            shellQuote(&adapterCsv),
        );
        let maxOut = (workspaces.len() * adapters.len() * limit * 256).clamp(128 * 1024, 1024 * 1024);
        let out = runSh(self, hostId, &script, Duration::from_secs(20), maxOut).await?;
        let text = out.stdoutText();
        if text.lines().next().is_some_and(|line| line.trim() == "__NO_PYTHON__") {
            return Ok(None);
        }
        let mut itemMap: HashMap<(usize, u8), Vec<CcHistoryItem>> = HashMap::new();
        let mut moreSet: HashSet<(usize, u8)> = HashSet::new();
        for line in text.lines() {
            let mut parts = line.splitn(8, '\t');
            match parts.next() {
                Some("I") => {
                    let Some(wsIdx) = parts.next().and_then(|s| s.trim().parse::<usize>().ok()) else {
                        continue;
                    };
                    if wsIdx >= workspaces.len() {
                        continue;
                    }
                    let Some(adapter) = (match parts.next() {
                        Some("claudeCode") => Some(Adapter::ClaudeCode),
                        Some("agy") => Some(Adapter::Agy),
                        Some("codex") => Some(Adapter::Codex),
                        _ => None,
                    }) else {
                        continue;
                    };
                    let Some(sessionId) = parts.next().map(|s| s.trim().to_owned()).filter(|id| validSessionId(id)) else {
                        continue;
                    };
                    let Some(size) = parts.next().and_then(|s| s.trim().parse::<u64>().ok()).filter(|&n| n > 0) else {
                        continue;
                    };
                    let Some(modifiedAt) = parts.next().and_then(|s| s.trim().parse::<u64>().ok()).map(|s| s * 1000) else {
                        continue;
                    };
                    let matchedCwd = parts
                        .next()
                        .map(str::trim)
                        .filter(|c| validCwd(c))
                        .map(str::to_owned)
                        .or_else(|| Some(workspaces[wsIdx].clone()));
                    let title = cleanTitle(parts.next().unwrap_or_default());
                    itemMap.entry((wsIdx, adapterKey(adapter))).or_default().push(CcHistoryItem {
                        sessionId,
                        title,
                        modifiedAt,
                        size,
                        cwd: matchedCwd,
                    });
                }
                Some("M") => {
                    let Some(wsIdx) = parts.next().and_then(|s| s.trim().parse::<usize>().ok()) else {
                        continue;
                    };
                    let Some(adapter) = (match parts.next() {
                        Some("claudeCode") => Some(Adapter::ClaudeCode),
                        Some("agy") => Some(Adapter::Agy),
                        Some("codex") => Some(Adapter::Codex),
                        _ => None,
                    }) else {
                        continue;
                    };
                    if wsIdx < workspaces.len() {
                        moreSet.insert((wsIdx, adapterKey(adapter)));
                    }
                }
                _ => {}
            }
        }
        let mut groups = Vec::with_capacity(workspaces.len() * adapters.len());
        for (wsIdx, cwd) in workspaces.iter().enumerate() {
            for &adapter in adapters {
                let key = (wsIdx, adapterKey(adapter));
                let items = itemMap.remove(&key).unwrap_or_default();
                let hasMore = moreSet.contains(&key);
                groups.push(CcHistoryBatchGroup {
                    cwd: cwd.clone(),
                    adapter,
                    items,
                    hasMore,
                });
            }
        }
        Ok(Some(groups))
    }

    async fn claudeHistory(&self, hostId: &str, cwd: &str, limit: usize) -> Result<CcHistory, RemoteError> {
        if !validCwd(cwd) {
            return Err(RemoteError::bad("远端目录须是绝对路径"));
        }
        self.hosts.get(hostId).await?;
        let ws = vec![cwd.to_owned()];
        if let Some(mut groups) = self.tryBatchPythonChunk(hostId, &ws, &[Adapter::ClaudeCode], limit).await? {
            if let Some(group) = groups.pop() {
                return Ok(CcHistory {
                    items: group.items,
                    hasMore: group.hasMore,
                });
            }
            return Ok(CcHistory {
                items: Vec::new(),
                hasMore: false,
            });
        }
        self.claudeHistoryPosix(hostId, cwd, limit).await
    }

    async fn claudeHistoryPosix(&self, hostId: &str, cwd: &str, limit: usize) -> Result<CcHistory, RemoteError> {
        let dir: String = cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let probeLimit = limit + 1;
        let script = format!(
            "H=\"${{CLAUDE_CONFIG_DIR:-$HOME/.claude}}\"\n\
d=\"$H/projects/\"{}\n\
[ -d \"$d\" ] || exit 0\n\
cd \"$d\" || exit 0\n\
n=0\n\
ls -t 2>/dev/null | awk '/\\.jsonl$/ && !/^agent-/{{print}}' | while IFS= read -r f; do\n\
  sm=$(stat -c '%s %Y' \"$f\" 2>/dev/null || stat -f '%z %m' \"$f\" 2>/dev/null) || continue\n\
  set -- $sm\n\
  [ \"${{1:-0}}\" -gt 0 ] 2>/dev/null || continue\n\
  head -c 4096 \"$f\" 2>/dev/null | grep -Eq '\"isSidechain\"[[:space:]]*:[[:space:]]*true|\"agentId\"[[:space:]]*:[[:space:]]*\"' && continue\n\
  grep -Eq '\"type\"[[:space:]]*:[[:space:]]*\"(assistant|user)\"' \"$f\" 2>/dev/null || continue\n\
  n=$((n + 1))\n\
  if [ \"$n\" -gt {limit} ]; then\n\
    printf '__MORE__\\t1\\n'\n\
    break\n\
  fi\n\
  t=$(awk 'BEGIN{{ct=\"\";at=\"\"}} /\"customTitle\"[[:space:]]*:/{{s=$0;sub(/.*\"customTitle\"[[:space:]]*:[[:space:]]*\"/,\"\",s);sub(/\".*/,\"\",s);if(s!=\"\") ct=s}} /\"aiTitle\"[[:space:]]*:/{{s=$0;sub(/.*\"aiTitle\"[[:space:]]*:[[:space:]]*\"/,\"\",s);sub(/\".*/,\"\",s);if(s!=\"\") at=s}} END{{if(ct!=\"\") printf \"%s\", ct; else if(at!=\"\") printf \"%s\", at}}' \"$f\" 2>/dev/null)\n\
  at=$(tail -c 1048576 \"$f\" 2>/dev/null | grep -E '\"type\"[[:space:]]*:[[:space:]]*\"(assistant|user)\"' | grep -Ev '\"(isMeta|isCompactSummary|isVisibleInTranscriptOnly)\"[[:space:]]*:[[:space:]]*true' | tail -n 1 | sed -n 's/.*\"timestamp\"[[:space:]]*:[[:space:]]*\"\\([0-9-]*\\)T\\([0-9:]*\\).*/\\1 \\2/p')\n\
  [ -z \"$at\" ] || at=$(date -u -d \"$at\" +%s 2>/dev/null || date -j -u -f '%Y-%m-%d %H:%M:%S' \"$at\" +%s 2>/dev/null)\n\
  printf '%s\\t%s\\t%s\\t%s\\n' \"${{f%.jsonl}}\" \"$1\" \"${{at:-$2}}\" \"$t\"\n\
  [ \"$n\" -ge {probeLimit} ] && break\n\
done\n\
exit 0\n",
            shellQuote(&dir)
        );
        let out = runSh(self, hostId, &script, Duration::from_secs(20), 256 * 1024).await?;
        let cwdOwned = cwd.to_owned();
        let mut hasMore = false;
        let mut items = Vec::new();
        for line in out.stdoutText().lines() {
            if line.starts_with("__MORE__\t") {
                hasMore = true;
                continue;
            }
            let mut parts = line.splitn(4, '\t');
            let Some(sessionId) = parts.next().map(|s| s.trim().to_owned()).filter(|id| validSessionId(id)) else {
                continue;
            };
            let Some(size) = parts.next().and_then(|s| s.trim().parse::<u64>().ok()).filter(|&n| n > 0) else {
                continue;
            };
            let Some(modifiedAt) = parts.next().and_then(|s| s.trim().parse::<u64>().ok()).map(|s| s * 1000) else {
                continue;
            };
            let title = cleanTitle(parts.next().unwrap_or_default());
            items.push(CcHistoryItem {
                sessionId,
                title,
                modifiedAt,
                size,
                cwd: Some(cwdOwned.clone()),
            });
        }
        Ok(CcHistory { items, hasMore })
    }

    /// 远端最近的 `agy` 顶层主会话（只读 `$HOME/.gemini/antigravity-cli/conversation_summaries.db` 与 `brain/<uuid>/.system_generated/logs/transcript.jsonl`，绝不触碰凭据）。
    /// `filterByCwd` 为 `true` 时只返回 `workspace_uris` 匹配 `cwd` 且含可读内容的顶层主会话（跳过子代理）。
    async fn agyHistory(&self, hostId: &str, cwd: &str, filterByCwd: bool, limit: usize) -> Result<CcHistory, RemoteError> {
        if filterByCwd && !validCwd(cwd) {
            return Err(RemoteError::bad("远端目录须是绝对路径"));
        }
        self.hosts.get(hostId).await?;
        if filterByCwd {
            let ws = vec![cwd.to_owned()];
            if let Some(mut groups) = self.tryBatchPythonChunk(hostId, &ws, &[Adapter::Agy], limit).await?
                && let Some(group) = groups.pop()
            {
                return Ok(CcHistory {
                    items: group.items,
                    hasMore: group.hasMore,
                });
            }
            return Ok(CcHistory {
                items: Vec::new(),
                hasMore: false,
            });
        }
        let script = format!(
            "if command -v python3 >/dev/null 2>&1; then\n\
  python3 -c {} {limit}\n\
  exit 0\n\
fi\n\
A=\"$HOME/.gemini/antigravity-cli/brain\"\n\
[ -d \"$A\" ] || exit 0\n\
tab=$(printf '\\t')\n\
n=0\n\
find \"$A\" -maxdepth 4 -path '*/.system_generated/logs/transcript.jsonl' -type f 2>/dev/null | while IFS= read -r f; do\n\
  sm=$(stat -c '%Y %s' \"$f\" 2>/dev/null || stat -f '%m %z' \"$f\" 2>/dev/null) || continue\n\
  set -- $sm\n\
  [ \"${{2:-0}}\" -gt 0 ] 2>/dev/null || continue\n\
  printf '%s\\t%s\\t%s\\n' \"$1\" \"$2\" \"$f\"\n\
done | sort -rn | while IFS=\"$tab\" read -r mt sz f; do\n\
  first=$(head -n 1 \"$f\" 2>/dev/null | head -c 4096 | tr '\\r\\n\\t' '   ')\n\
  printf '%s' \"$first\" | grep -Eq '\"type\"[[:space:]]*:[[:space:]]*\"SYSTEM_MESSAGE\"' && continue\n\
  grep -Eq '\"type\"[[:space:]]*:[[:space:]]*\"USER_INPUT\"' \"$f\" 2>/dev/null || continue\n\
  n=$((n + 1))\n\
  if [ \"$n\" -gt {limit} ]; then\n\
    printf '__MORE__\\t1\\n'\n\
    break\n\
  fi\n\
  id=${{f#\"$A/\"}}\n\
  id=${{id%%/*}}\n\
  printf '%s\\t%s\\t%s\\t\\t%s\\n' \"$id\" \"$sz\" \"$mt\" \"$first\"\n\
done\n\
exit 0\n",
            shellQuote(agyUnfilteredHistoryPy),
        );
        let out = runSh(self, hostId, &script, Duration::from_secs(20), 256 * 1024).await?;
        let mut hasMore = false;
        let mut items = Vec::new();
        for line in out.stdoutText().lines() {
            if line.starts_with("__MORE__\t") {
                hasMore = true;
                continue;
            }
            let mut parts = line.splitn(5, '\t');
            let Some(sessionId) = parts.next().map(|s| s.trim().to_owned()).filter(|id| validSessionId(id)) else {
                continue;
            };
            let Some(size) = parts.next().and_then(|s| s.trim().parse::<u64>().ok()).filter(|&n| n > 0) else {
                continue;
            };
            let Some(modifiedAt) = parts.next().and_then(|s| s.trim().parse::<u64>().ok()).map(|s| s * 1000) else {
                continue;
            };
            let matchedCwd = parts.next().map(str::trim).filter(|c| validCwd(c)).map(str::to_owned);
            let rawTitle = parts.next().unwrap_or_default().trim();
            let title = if rawTitle.starts_with('{') {
                serde_json::from_str::<serde_json::Value>(rawTitle)
                    .ok()
                    .and_then(|v| v.get("content").and_then(serde_json::Value::as_str).and_then(agyTitleFromContent))
                    .map(|t| cleanTitle(&t))
                    .unwrap_or_default()
            } else {
                cleanTitle(rawTitle)
            };
            items.push(CcHistoryItem {
                sessionId,
                title,
                modifiedAt,
                size,
                cwd: matchedCwd,
            });
        }
        Ok(CcHistory { items, hasMore })
    }
}
