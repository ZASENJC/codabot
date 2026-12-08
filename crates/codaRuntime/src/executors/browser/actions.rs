//! 工具动作与人工输入。
use super::super::{failure, internal, invalid};
use super::keys::{combination, keyEvent, modifierBit, modifierMask};
use super::policy::{Policy, isWebUrl, privateNetworkMessage};
use super::session::{Entry, Session, Tab};
use coda_contracts::{HostBrowserInputAction as Action, HostFailure};
use serde_json::{Map, Value, json};
use std::{sync::atomic::Ordering, time::Duration};

const loadTimeout: Duration = Duration::from_secs(20);
const snapshotPage: usize = 60;
const maxSnapshotEntries: usize = 20_000;
// 低于 v2 控制通道上限，超标时逐级降质量。
const maxScreenshotBase64: usize = 2_100_000;

fn text<'a>(args: &'a Map<String, Value>, key: &str, limit: usize) -> Result<&'a str, HostFailure> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|value| value.chars().count() <= limit)
        .ok_or_else(|| invalid(format!("参数 {key} 缺失或超出长度")))
}

fn offset(args: &Map<String, Value>) -> Result<usize, HostFailure> {
    match args.get("offset") {
        None => Ok(0),
        Some(value) => value
            .as_u64()
            .map(|n| n as usize)
            .ok_or_else(|| invalid("offset 必须为大于等于 0 的整数")),
    }
}

/// 发起一次会换页的操作并等待 DOMContentLoaded。
async fn navigate(session: &Session, policy: &Policy, url: &str) -> Result<(), HostFailure> {
    let allowPrivate = session.allowPrivate.load(Ordering::Relaxed);
    policy.assertNavigable(url, allowPrivate).await?;
    let tab = session.current()?;
    session.published.send_modify(|state| state.error = None);
    let result = session
        .send(&tab, "Page.navigate", json!({"url": url}))
        .await?;
    if let Some(error) = result["errorText"].as_str().filter(|e| !e.is_empty()) {
        return Err(
            match error.contains("ERR_BLOCKED_BY_CLIENT") && !allowPrivate {
                true => failure(403, "FORBIDDEN", privateNetworkMessage),
                false => failure(502, "BROWSER_ERROR", format!("无法打开网页：{error}")),
            },
        );
    }
    // 同文档跳转没有 loaderId，也不会再触发加载事件。
    if result["loaderId"].is_string() {
        session
            .waitFor(loadTimeout, |state| {
                state
                    .tabs
                    .iter()
                    .any(|t| t.id == tab.id && t.loads > tab.loads)
            })
            .await?;
    }
    // 重定向被拦截时 Page.navigate 不一定带 errorText。
    let blocked = session.published.borrow().error.clone();
    match blocked {
        Some(message) => Err(failure(403, "FORBIDDEN", message)),
        None => Ok(()),
    }
}

async fn history(session: &Session, step: i64) -> Result<(), HostFailure> {
    let tab = session.current()?;
    let loaded = |loads: u64, id: String| {
        move |state: &super::session::State| {
            state.tabs.iter().any(|t| t.id == id && t.loads > loads)
        }
    };
    if step == 0 {
        session.send(&tab, "Page.reload", json!({})).await?;
    } else {
        let history = session
            .send(&tab, "Page.getNavigationHistory", json!({}))
            .await?;
        let index = history["currentIndex"].as_i64().unwrap_or(0) + step;
        let Some(entry) = usize::try_from(index)
            .ok()
            .and_then(|i| history["entries"].get(i))
        else {
            return Ok(());
        };
        session
            .send(
                &tab,
                "Page.navigateToHistoryEntry",
                json!({"entryId": entry["id"]}),
            )
            .await?;
    }
    // 往返缓存或同文档历史可能不触发加载事件，短暂等待后照常返回。
    let _ = session
        .waitFor(Duration::from_secs(5), loaded(tab.loads, tab.id.clone()))
        .await;
    Ok(())
}

fn property<'a>(node: &'a Value, name: &str) -> Option<&'a Value> {
    node["properties"]
        .as_array()?
        .iter()
        .find(|p| p["name"] == name)
        .map(|p| &p["value"]["value"])
}

fn clip(value: &str) -> String {
    value.chars().take(500).collect()
}

fn walk(nodes: &[Value], entries: &mut Vec<Entry>) {
    let index: std::collections::HashMap<&str, &Value> = nodes
        .iter()
        .filter_map(|node| Some((node["nodeId"].as_str()?, node)))
        .collect();
    let mut stack: Vec<(&Value, usize)> = nodes
        .iter()
        .filter(|node| node["parentId"].is_null())
        .map(|node| (node, 0))
        .collect();
    stack.reverse();
    let mut visited = 0;
    while let Some((node, depth)) = stack.pop() {
        visited += 1;
        if entries.len() >= maxSnapshotEntries || visited > nodes.len() {
            break;
        }
        let role = node["role"]["value"].as_str().unwrap_or_default();
        let name = node["name"]["value"].as_str().unwrap_or_default();
        let focusable = property(node, "focusable") == Some(&Value::Bool(true));
        let skip = node["ignored"] == true
            || role == "InlineTextBox"
            || (matches!(role, "none" | "generic" | "LineBreak") && name.is_empty() && !focusable);
        if !skip {
            let mut line = format!("{role} {}", Value::from(clip(name)));
            if let Some(value) = node["value"].get("value") {
                let value = value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_owned);
                line.push_str(&format!(" value={}", Value::from(clip(&value))));
            }
            if property(node, "disabled") == Some(&Value::Bool(true)) {
                line.push_str(" disabled");
            }
            if let Some(checked) = property(node, "checked") {
                let checked = checked
                    .as_str()
                    .map_or_else(|| checked.to_string(), str::to_owned);
                line.push_str(&format!(" checked={checked}"));
            }
            entries.push(Entry {
                line,
                depth,
                node: node["backendDOMNodeId"].as_i64(),
            });
        }
        let next = if skip { depth } else { depth + 1 };
        if let Some(children) = node["childIds"].as_array() {
            for child in children.iter().rev() {
                if let Some(child) = child.as_str().and_then(|id| index.get(id)) {
                    stack.push((child, next));
                }
            }
        }
    }
}

fn childFrames(tree: &Value, frames: &mut Vec<String>) {
    for child in tree["childFrames"].as_array().into_iter().flatten() {
        if let Some(id) = child["frame"]["id"].as_str() {
            frames.push(id.to_owned());
        }
        childFrames(child, frames);
    }
}

async fn snapshot(session: &Session, offset: usize) -> Result<Value, HostFailure> {
    let tab = session.current()?;
    let changed = || failure(409, "PAGE_CHANGED", "页面已变化，请重新读取快照");
    if offset == 0 {
        let version = {
            let mut state = session.lock();
            state.clearRefs();
            state.snapshotVersion
        };
        let main = session
            .send(&tab, "Accessibility.getFullAXTree", json!({}))
            .await?;
        let mut entries = Vec::new();
        walk(
            main["nodes"].as_array().map_or(&[], Vec::as_slice),
            &mut entries,
        );
        // ACT: 只包含同进程子框架；跨进程 iframe 需按其独立 CDP 会话读取。
        let mut frames = Vec::new();
        let tree = session.send(&tab, "Page.getFrameTree", json!({})).await?;
        childFrames(&tree["frameTree"], &mut frames);
        for frame in frames.into_iter().take(32) {
            if let Ok(child) = session
                .send(
                    &tab,
                    "Accessibility.getFullAXTree",
                    json!({"frameId": frame}),
                )
                .await
            {
                walk(
                    child["nodes"].as_array().map_or(&[], Vec::as_slice),
                    &mut entries,
                );
            }
        }
        let mut state = session.lock();
        if state.snapshotVersion != version {
            return Err(changed());
        }
        state.snapshot = entries;
    }
    let mut state = session.lock();
    let total = state.snapshot.len();
    if total == 0 && offset > 0 {
        return Err(invalid("页面已变化，请从 offset: 0 重新读取快照"));
    }
    if offset > total {
        return Err(invalid("快照 offset 超出内容范围"));
    }
    let version = state.snapshotVersion;
    let end = (offset + snapshotPage).min(total);
    let mut lines = Vec::with_capacity(end - offset);
    let mut refs = Vec::new();
    for (index, entry) in state.snapshot[offset..end].iter().enumerate() {
        let name = format!("r{version}_{}", offset + index + 1);
        let marker = match entry.node {
            Some(node) => {
                refs.push((name.clone(), node));
                format!("[{name}] ")
            }
            None => String::new(),
        };
        lines.push(format!(
            "{}{marker}{}",
            "  ".repeat(entry.depth.min(8)),
            entry.line
        ));
    }
    state.refs.extend(refs);
    let next = (end < total).then_some(end);
    let more = if next.is_some() {
        "快照已分页，继续调用 snapshot 并使用 nextOffset。"
    } else {
        ""
    };
    Ok(json!({
        "snapshot": lines.join("\n"), "offset": offset, "nextOffset": next, "total": total,
        "notice": format!("名称和数值超过 500 字符时已截断；完整正文使用 read。{more}"),
    }))
}

async fn read(session: &Session, offset: usize) -> Result<Value, HostFailure> {
    let tab = session.current()?;
    let expression = format!(
        "(offset => {{ const text = document.body?.innerText ?? ''; if (offset > text.length) return null; \
         let end = Math.min(offset + 12000, text.length); const last = text.charCodeAt(end - 1); \
         if (end < text.length && last >= 0xd800 && last <= 0xdbff) end--; \
         return {{ text: text.slice(offset, end), offset, total: text.length, nextOffset: end < text.length ? end : null }}; }})({offset})"
    );
    let mut result = session
        .send(
            &tab,
            "Runtime.evaluate",
            json!({"expression": expression, "returnByValue": true}),
        )
        .await?;
    let value = result["result"]["value"].take();
    match value.is_object() {
        true => Ok(value),
        false => Err(invalid("正文 offset 超出内容范围")),
    }
}

async fn callOn(
    session: &Session,
    tab: &Tab,
    object: &Value,
    function: &str,
    argument: Value,
) -> Result<Value, HostFailure> {
    let mut result = session
        .send(
            tab,
            "Runtime.callFunctionOn",
            json!({"objectId": object, "functionDeclaration": function,
                   "arguments": [{"value": argument}], "returnByValue": true}),
        )
        .await?;
    Ok(result["result"]["value"].take())
}

async fn mouse(session: &Session, tab: &Tab, event: Value) -> Result<(), HostFailure> {
    session.send(tab, "Input.dispatchMouseEvent", event).await?;
    Ok(())
}

async fn press(session: &Session, tab: &Tab, raw: &str) -> Result<(), HostFailure> {
    let (modifiers, key) = combination(raw)?;
    let mask = modifierMask(&modifiers);
    keyEvent(&key, true, mask)?;
    let mut result = Ok(());
    for modifier in &modifiers {
        let event = keyEvent(modifier, true, mask)?;
        result = session
            .send(tab, "Input.dispatchKeyEvent", event)
            .await
            .map(drop);
    }
    if result.is_ok() {
        for down in [true, false] {
            let event = keyEvent(&key, down, mask)?;
            result = session
                .send(tab, "Input.dispatchKeyEvent", event)
                .await
                .map(drop);
        }
    }
    // 无论成败都抬起修饰键。
    for modifier in modifiers.iter().rev() {
        let event = keyEvent(modifier, false, 0)?;
        let _ = session.send(tab, "Input.dispatchKeyEvent", event).await;
    }
    result
}

macro_rules! sensitivePredicateJs {
    () => {
        r#"const isSensitive = el => {
            if (!el || el.nodeType !== 1) return false;
            const tag = String(el.tagName || '').toUpperCase();
            const type = String(el.getAttribute('type') || el.type || '').trim().toLowerCase();
            if (tag === 'INPUT' && type === 'password') return true;
            const ac = String(el.getAttribute('autocomplete') || (typeof el.autocomplete === 'string' ? el.autocomplete : '') || '').toLowerCase();
            return ac.split(/\s+/).some(t => t === 'current-password' || t === 'new-password' || t === 'one-time-code' || t.startsWith('cc-'));
        };"#
    };
}

macro_rules! deepActiveSensitiveJs {
    () => {
        r#"const activeSensitiveState = doc => {
            let el = doc?.activeElement;
            for (let i = 0; i < 16 && el; i++) {
                if (isSensitive(el)) return 'sensitive';
                const tag = String(el.tagName || '').toUpperCase();
                if (tag === 'IFRAME' || tag === 'FRAME') {
                    try {
                        const sub = el.contentDocument;
                        if (!sub) return 'crossOriginIframe';
                        const inner = sub.activeElement;
                        if (!inner || inner === el) return 'safe';
                        el = inner;
                        continue;
                    } catch {
                        return 'crossOriginIframe';
                    }
                }
                let next = null;
                try {
                    if (el.shadowRoot?.activeElement && el.shadowRoot.activeElement !== el) next = el.shadowRoot.activeElement;
                } catch {}
                if (!next) break;
                el = next;
            }
            return isSensitive(el) ? 'sensitive' : 'safe';
        };"#
    };
}

const inspectElement: &str = concat!(
    "function() { ",
    sensitivePredicateJs!(),
    " const e = this.nodeType === 1 ? this : this.parentElement; ",
    r#"const checkTarget = el => {
        if (!el || el.nodeType !== 1) return false;
        if (isSensitive(el)) return true;
        const tag = String(el.tagName || '').toUpperCase();
        if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return false;
        const label = el.closest?.('label');
        if (label?.control && isSensitive(label.control)) return true;
        for (const child of el.querySelectorAll?.('input, textarea, select') ?? []) {
            if (isSensitive(child)) return true;
        }
        for (const child of el.shadowRoot?.querySelectorAll?.('input, textarea, select') ?? []) {
            if (isSensitive(child)) return true;
        }
        return false;
    };
    return { connected: this.isConnected, href: e?.closest('a[href]')?.getAttribute('href') ?? null, base: this.ownerDocument.baseURI, sensitive: checkTarget(e) }; }"#
);
const fillElement: &str = concat!(
    "function(text) { ",
    sensitivePredicateJs!(),
    deepActiveSensitiveJs!(),
    r#" const e = this.nodeType === 1 ? this : this.parentElement; if (!e) return 'invalid'; e.focus();
    if (isSensitive(e) || activeSensitiveState(e.ownerDocument) !== 'safe') return 'sensitive';
    const notify = () => { e.dispatchEvent(new Event('input', { bubbles: true })); e.dispatchEvent(new Event('change', { bubbles: true })); };
    if (e.tagName === 'SELECT') { const o = [...e.options].find(o => o.value === text || o.label === text); if (!o) return 'invalid'; e.value = o.value; notify(); return 'done'; }
    if (e.tagName === 'INPUT' && ['color','date','datetime-local','month','range','time','week'].includes(e.type)) { e.value = text; notify(); return 'done'; }
    if (e.tagName === 'INPUT' || e.tagName === 'TEXTAREA') { e.select(); return 'type'; }
    if (e.isContentEditable) { const r = document.createRange(); r.selectNodeContents(e); const s = getSelection(); s.removeAllRanges(); s.addRange(r); return 'type'; }
    return 'invalid'; }"#
);
const activeSensitiveExpr: &str = concat!(
    "(() => { ",
    sensitivePredicateJs!(),
    deepActiveSensitiveJs!(),
    " return activeSensitiveState(document); })()"
);
const iframeActiveSensitiveExpr: &str = concat!(
    "(() => { ",
    sensitivePredicateJs!(),
    deepActiveSensitiveJs!(),
    " if (!document.hasFocus()) return 'unfocused'; return activeSensitiveState(document); })()"
);

fn sensitiveTypeError() -> HostFailure {
    failure(
        403,
        "SENSITIVE_INPUT",
        "该输入框为密码、支付卡或验证码等敏感输入，已禁止 Agent 代填，请主人在浏览器画面中亲自输入",
    )
}

fn sensitiveKeyError() -> HostFailure {
    failure(
        403,
        "SENSITIVE_INPUT",
        "当前焦点位于密码、支付卡或验证码等敏感输入框，已禁止 Agent 逐键代填，请主人在浏览器画面中亲自输入",
    )
}

async fn assertActiveNotSensitive(session: &Session, tab: &Tab) -> Result<(), HostFailure> {
    let result = session
        .send(
            tab,
            "Runtime.evaluate",
            json!({"expression": activeSensitiveExpr, "returnByValue": true}),
        )
        .await
        .map_err(|_| sensitiveKeyError())?;
    if result.get("exceptionDetails").is_some() {
        return Err(sensitiveKeyError());
    }
    match result["result"]["value"].as_str() {
        Some("safe") => Ok(()),
        Some("crossOriginIframe") => {
            // 焦点落在跨源 iframe（OOPIF）内：逐个核查已附加的 iframe CDP 会话；任一命中敏感输入或无法核验时 fail-closed 拒绝。
            let iframes = session.lock().iframes.clone();
            let mut focusedSafe = false;
            for iframeSession in iframes {
                let Ok(reply) = session
                    .cdp
                    .call(
                        Some(&iframeSession),
                        "Runtime.evaluate",
                        json!({"expression": iframeActiveSensitiveExpr, "returnByValue": true}),
                    )
                    .await
                else {
                    continue;
                };
                if reply.get("exceptionDetails").is_some() {
                    return Err(sensitiveKeyError());
                }
                match reply["result"]["value"].as_str() {
                    Some("unfocused") => {}
                    Some("safe") => focusedSafe = true,
                    _ => return Err(sensitiveKeyError()),
                }
            }
            if focusedSafe {
                Ok(())
            } else {
                Err(sensitiveKeyError())
            }
        }
        _ => Err(sensitiveKeyError()),
    }
}

async fn element(
    session: &Session,
    policy: &Policy,
    action: Action,
    args: &Map<String, Value>,
) -> Result<(), HostFailure> {
    let stale = || {
        failure(
            409,
            "STALE_REF",
            "元素引用已失效，请重新读取 snapshot 后操作",
        )
    };
    let reference = text(args, "ref", 100)?;
    let tab = session.current()?;
    let node = *session.lock().refs.get(reference).ok_or_else(stale)?;
    let object = session
        .send(&tab, "DOM.resolveNode", json!({"backendNodeId": node}))
        .await
        .map_err(|_| stale())?["object"]["objectId"]
        .clone();
    let info = callOn(session, &tab, &object, inspectElement, Value::Null).await?;
    if info["connected"] != true {
        return Err(stale());
    }
    if let Some(href) = info["href"].as_str() {
        let target = info["base"]
            .as_str()
            .and_then(|base| url::Url::parse(base).ok())
            .and_then(|base| base.join(href).ok())
            .or_else(|| url::Url::parse(href).ok())
            .ok_or_else(|| invalid("链接地址无效"))?;
        if !isWebUrl(target.as_str()) {
            return Err(invalid("不能打开非 HTTP/HTTPS 链接"));
        }
        policy
            .assertNavigable(
                target.as_str(),
                session.allowPrivate.load(Ordering::Relaxed),
            )
            .await?;
    }
    if action == Action::Type {
        if info["sensitive"] == true {
            return Err(sensitiveTypeError());
        }
        let value = text(args, "text", 20_000)?;
        match callOn(session, &tab, &object, fillElement, json!(value))
            .await?
            .as_str()
        {
            Some("sensitive") => return Err(sensitiveTypeError()),
            Some("done") => {}
            Some("type") if value.is_empty() => press(session, &tab, "Delete").await?,
            Some("type") => {
                session
                    .send(&tab, "Input.insertText", json!({"text": value}))
                    .await?;
            }
            _ => return Err(invalid("该元素不支持填写")),
        }
        return Ok(());
    }
    session
        .send(
            &tab,
            "DOM.scrollIntoViewIfNeeded",
            json!({"backendNodeId": node}),
        )
        .await?;
    let quads = session
        .send(&tab, "DOM.getContentQuads", json!({"backendNodeId": node}))
        .await?;
    let quad = quads["quads"][0]
        .as_array()
        .filter(|quad| quad.len() == 8)
        .ok_or_else(|| invalid("元素不可见，无法点击"))?;
    let center = |from: usize| {
        quad.iter()
            .skip(from)
            .step_by(2)
            .filter_map(Value::as_f64)
            .sum::<f64>()
            / 4.0
    };
    let (x, y) = (center(0), center(1));
    mouse(session, &tab, json!({"type": "mouseMoved", "x": x, "y": y})).await?;
    if action == Action::Click {
        for kind in ["mousePressed", "mouseReleased"] {
            mouse(
                session,
                &tab,
                json!({"type": kind, "x": x, "y": y, "button": "left", "clickCount": 1}),
            )
            .await?;
        }
    }
    Ok(())
}

async fn tabs(session: &Session, offset: usize) -> Result<Value, HostFailure> {
    let (all, current) = {
        let state = session.lock();
        (state.tabs.clone(), state.current.clone())
    };
    if offset > all.len() {
        return Err(invalid("标签页 offset 超出内容范围"));
    }
    let mut result = Vec::new();
    for tab in all.iter().skip(offset).take(20) {
        let info = session
            .cdp
            .call(None, "Target.getTargetInfo", json!({"targetId": tab.id}))
            .await
            .unwrap_or_default();
        let title: String = info["targetInfo"]["title"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .take(300)
            .collect();
        let url: String = match isWebUrl(&tab.url) {
            true => tab.url.chars().take(2000).collect(),
            false => "about:blank".into(),
        };
        result.push(
            json!({"tabId": tab.id, "url": url, "title": title, "active": tab.id == current}),
        );
    }
    let next = (offset + 20 < all.len()).then_some(offset + 20);
    Ok(json!({"tabs": result, "total": all.len(), "nextOffset": next}))
}

pub(super) async fn openNewTab(session: &Session) -> Result<(), HostFailure> {
    if session.lock().tabs.len() >= super::session::maxTabs {
        return Err(invalid("当前浏览器会话打开的标签页数量已达上限"));
    }
    let created = session
        .cdp
        .call(None, "Target.createTarget", json!({"url": "about:blank"}))
        .await?;
    let id = created["targetId"]
        .as_str()
        .ok_or_else(|| internal("无法打开新标签页"))?
        .to_owned();
    session
        .waitFor(Duration::from_secs(10), |state| {
            state.tabs.iter().any(|t| t.id == id && t.ready)
        })
        .await?;
    session.activate(&id).await
}

pub(super) async fn closeTab(session: &Session, id: &str) -> Result<(), HostFailure> {
    if session.lock().tab(id).is_none() {
        return Err(failure(404, "NOT_FOUND", "标签页不属于当前浏览器会话"));
    }
    if session.lock().tabs.len() == 1 {
        session.close();
        return Ok(());
    }
    session
        .cdp
        .call(None, "Target.closeTarget", json!({"targetId": id}))
        .await?;
    session
        .waitFor(Duration::from_secs(10), |state| {
            state.tabs.iter().all(|t| t.id != id)
                && state.tabs.iter().any(|t| t.id == state.current)
        })
        .await
}

fn toolResult(session: &Session, data: Value, image: Option<String>) -> Value {
    let mut details = serde_json::to_value(session.published.borrow().clone()).unwrap_or_default();
    if let (Some(details), Value::Object(data)) = (details.as_object_mut(), data) {
        details.extend(data);
    }
    let mut content = vec![json!({"type": "text", "text": details.to_string()})];
    if let Some(image) = image {
        content.push(json!({"type": "image", "data": image, "mimeType": "image/jpeg"}));
    }
    json!({"content": content, "details": details})
}

fn controlReclaimed() -> HostFailure {
    failure(
        409,
        "CONTROL_RECLAIMED",
        "主人已接管当前浏览器画面，Agent 交互操作已暂停；请等待主人操作完成并点击「交还」后再继续（只读动作 snapshot / read / screenshot / tabs 仍可用）",
    )
}

fn requiresAgentControl(action: Action, args: &Map<String, Value>) -> bool {
    match action {
        Action::Click
        | Action::Hover
        | Action::Type
        | Action::PressKey
        | Action::Scroll
        | Action::Navigate
        | Action::NewTab
        | Action::SelectTab
        | Action::CloseTab => true,
        Action::Open => args.contains_key("url"),
        Action::Snapshot | Action::Read | Action::Screenshot | Action::Tabs | Action::Close => {
            false
        }
    }
}

/// 调用方已持有会话的动作队列。
pub(super) async fn perform(
    session: &Session,
    policy: &Policy,
    action: Action,
    args: &Map<String, Value>,
) -> Result<Value, HostFailure> {
    let needsControl = requiresAgentControl(action, args);
    let epochBefore = session.controlEpoch();
    if needsControl && session.isHumanControlled() {
        return Err(controlReclaimed());
    }
    if action == Action::Close {
        session.close();
        return Ok(toolResult(session, Value::Null, None));
    }
    let tab = session.current()?;
    session.published.send_modify(|state| state.error = None);
    if matches!(
        action,
        Action::Navigate
            | Action::NewTab
            | Action::Click
            | Action::Hover
            | Action::Type
            | Action::PressKey
            | Action::Scroll
    ) {
        if let Some(tab) = session.lock().tab(&tab.id) {
            tab.input += 1;
        }
        session.releaseInput(&tab.id).await;
    }
    let url = args.get("url").and_then(Value::as_str);
    let mut data = Value::Null;
    let mut image = None;
    let outcome: Result<(), HostFailure> = async {
        match action {
            Action::Open | Action::Navigate | Action::NewTab => {
                if action == Action::NewTab {
                    openNewTab(session).await?;
                }
                match url {
                    Some(url) => navigate(session, policy, url).await?,
                    None if action == Action::Navigate => return Err(invalid("navigate 需要 url")),
                    None => {}
                }
            }
            Action::Snapshot => data = snapshot(session, offset(args)?).await?,
            Action::Read => data = read(session, offset(args)?).await?,
            Action::Click | Action::Hover | Action::Type => {
                element(session, policy, action, args).await?;
            }
            Action::PressKey => {
                let key = text(args, "key", 50)?;
                assertActiveNotSensitive(session, &tab).await?;
                press(session, &tab, key).await?;
            }
            Action::Scroll => {
                let amount = args.get("amount").map_or(Some(600), Value::as_i64);
                let amount = amount
                    .filter(|n| (1..=10_000).contains(n))
                    .ok_or_else(|| invalid("amount 必须是 1 到 10000 的整数"))?;
                let (x, y) = match text(args, "direction", 5)? {
                    "left" => (-amount, 0),
                    "right" => (amount, 0),
                    "up" => (0, -amount),
                    "down" => (0, amount),
                    _ => return Err(invalid("direction 必须是 up/down/left/right 之一")),
                };
                mouse(
                    session,
                    &tab,
                    json!({"type": "mouseMoved", "x": 640, "y": 400}),
                )
                .await?;
                mouse(
                    session,
                    &tab,
                    json!({"type": "mouseWheel", "x": 640, "y": 400, "deltaX": x, "deltaY": y}),
                )
                .await?;
            }
            Action::Screenshot => {
                for quality in [80, 50, 30] {
                    let mut shot = session
                        .send(
                            &tab,
                            "Page.captureScreenshot",
                            json!({"format": "jpeg", "quality": quality}),
                        )
                        .await?;
                    image = shot["data"].take().as_str().map(str::to_owned);
                    if image
                        .as_ref()
                        .is_some_and(|data| data.len() <= maxScreenshotBase64)
                    {
                        break;
                    }
                }
            }
            Action::Tabs => data = tabs(session, offset(args)?).await?,
            Action::SelectTab => session.activate(text(args, "tabId", 100)?).await?,
            Action::CloseTab => {
                let id = match args.get("tabId") {
                    Some(_) => text(args, "tabId", 100)?,
                    None => &tab.id,
                };
                closeTab(session, id).await?;
            }
            Action::Close => {}
        }
        Ok(())
    }
    .await;
    match &outcome {
        Ok(())
            if matches!(
                action,
                Action::Open
                    | Action::Navigate
                    | Action::NewTab
                    | Action::Type
                    | Action::PressKey
                    | Action::SelectTab
                    | Action::CloseTab
                    | Action::Close
            ) =>
        {
            session.setAttention(None);
        }
        Err(error) if error.code.as_str() == "SENSITIVE_INPUT" => {
            session.setAttention(Some("sensitiveInput"));
        }
        _ => {}
    }
    session.refresh().await;
    if needsControl && (session.isHumanControlled() || session.controlEpoch() != epochBefore) {
        return Err(controlReclaimed());
    }
    outcome?;
    Ok(toolResult(session, data, image))
}

fn coordinate(input: &Value, key: &str, min: f64, max: f64) -> Result<f64, HostFailure> {
    input[key]
        .as_f64()
        .filter(|v| (min..=max).contains(v))
        .ok_or_else(|| invalid(format!("参数 {key} 超出范围")))
}

fn modifiers(input: &Value) -> Result<Option<Vec<String>>, HostFailure> {
    let Some(items) = input.get("modifiers") else {
        return Ok(None);
    };
    items
        .as_array()
        .filter(|items| items.len() <= 4)
        .and_then(|items| {
            items
                .iter()
                .map(|item| {
                    item.as_str()
                        .filter(|k| modifierBit(k).is_some())
                        .map(str::to_owned)
                })
                .collect()
        })
        .map(Some)
        .ok_or_else(|| invalid("modifiers 无效"))
}

async fn holdKey(session: &Session, tab: &str, key: &str, down: bool) -> Result<(), HostFailure> {
    let (target, mask) = {
        let mut state = session.lock();
        let target = state
            .tab(tab)
            .ok_or_else(|| failure(409, "PAGE_CHANGED", "标签页已关闭"))?;
        if down {
            target.keys.insert(key.to_owned());
        } else if !target.keys.remove(key) {
            return Ok(());
        }
        (target.clone(), modifierMask(&target.keys))
    };
    session
        .send(
            &target,
            "Input.dispatchKeyEvent",
            keyEvent(key, down, mask)?,
        )
        .await?;
    Ok(())
}

/// 页面画面上的人工操作。调用方已持有动作队列并复核过页面版本。
pub(super) async fn manual(
    session: &Session,
    policy: &Policy,
    tab: &Tab,
    input: &Value,
) -> Result<(), HostFailure> {
    let kind = input["type"].as_str().unwrap_or_default();
    let event = input["event"].as_str().unwrap_or_default();
    if !(kind == "mouse" && event != "down") && !(kind == "key" && event == "up") {
        session.lock().clearRefs();
    }
    if matches!(kind, "mouse" | "click" | "wheel" | "key") {
        let skip = (kind == "key").then(|| input["key"].as_str()).flatten();
        if let Some(wanted) = modifiers(input)? {
            for key in ["Alt", "Control", "Meta", "Shift"] {
                let held = session
                    .lock()
                    .tab(&tab.id)
                    .is_some_and(|t| t.keys.contains(key));
                let want = wanted.iter().any(|k| k == key);
                if skip != Some(key) && held != want {
                    holdKey(session, &tab.id, key, want).await?;
                }
            }
        }
    }
    let mask = session
        .lock()
        .tab(&tab.id)
        .map_or(0, |t| modifierMask(&t.keys));
    match kind {
        "mouse" | "click" | "wheel" => {
            let free = kind == "mouse" && event != "down";
            let low = if kind == "mouse" { -100_000.0 } else { 0.0 };
            let x = coordinate(input, "x", low, 100_000.0)?;
            let y = coordinate(input, "y", low, 100_000.0)?;
            let (width, height) = session.lock().frameSize(&tab.id);
            if !free && (x < 0.0 || y < 0.0 || x >= width || y >= height) {
                return Err(invalid("输入坐标超出浏览器画面"));
            }
            let metrics = session
                .send(tab, "Page.getLayoutMetrics", json!({}))
                .await?;
            let viewport = &metrics["cssVisualViewport"];
            let x = x * viewport["clientWidth"].as_f64().unwrap_or(width) / width;
            let y = y * viewport["clientHeight"].as_f64().unwrap_or(height) / height;
            mouse(
                session,
                tab,
                json!({"type": "mouseMoved", "x": x, "y": y, "modifiers": mask}),
            )
            .await?;
            if kind == "wheel" {
                let dx = coordinate(input, "deltaX", -10_000.0, 10_000.0)?;
                let dy = coordinate(input, "deltaY", -10_000.0, 10_000.0)?;
                return mouse(session, tab, json!({"type": "mouseWheel", "x": x, "y": y, "deltaX": dx, "deltaY": dy, "modifiers": mask})).await;
            }
            let button = match input["button"].as_str().unwrap_or("left") {
                name @ ("left" | "right" | "middle") => name,
                _ => return Err(invalid("button 无效")),
            };
            let count = input["clickCount"].as_u64().unwrap_or(1).clamp(1, 2);
            let event = |kind: &str| json!({"type": kind, "x": x, "y": y, "button": button, "clickCount": count, "modifiers": mask});
            match (kind, input["event"].as_str()) {
                ("click", _) => {
                    let pressed = mouse(session, tab, event("mousePressed")).await;
                    let released = mouse(session, tab, event("mouseReleased")).await;
                    pressed.and(released)?;
                }
                (_, Some("down")) => {
                    if let Some(tab) = session.lock().tab(&tab.id) {
                        tab.buttons.insert(button.to_owned());
                    }
                    mouse(session, tab, event("mousePressed")).await?;
                }
                (_, Some("up")) => {
                    let held = session
                        .lock()
                        .tab(&tab.id)
                        .is_some_and(|t| t.buttons.remove(button));
                    if held {
                        mouse(session, tab, event("mouseReleased")).await?;
                    }
                }
                (_, Some("move")) => {}
                _ => return Err(invalid("鼠标事件无效")),
            }
        }
        "key" => {
            let key = text(
                input.as_object().ok_or_else(|| invalid("输入无效"))?,
                "key",
                50,
            )?;
            match input["event"].as_str().unwrap_or("press") {
                "press" => press(session, tab, key).await?,
                "down" => holdKey(session, &tab.id, key, true).await?,
                "up" => holdKey(session, &tab.id, key, false).await?,
                _ => return Err(invalid("按键事件无效")),
            }
        }
        "text" => {
            let value = text(
                input.as_object().ok_or_else(|| invalid("输入无效"))?,
                "text",
                20_000,
            )?;
            session
                .send(tab, "Input.insertText", json!({"text": value}))
                .await?;
        }
        "navigate" | "back" | "forward" | "reload" => {
            session.releaseInput(&tab.id).await;
            match kind {
                "navigate" => {
                    let url = input["url"].as_str().ok_or_else(|| invalid("缺少 url"))?;
                    navigate(session, policy, url).await?;
                }
                "back" => history(session, -1).await?,
                "forward" => history(session, 1).await?,
                _ => history(session, 0).await?,
            }
        }
        _ => return Err(invalid("不支持的浏览器输入")),
    }
    if matches!(kind, "text" | "navigate" | "back" | "forward" | "reload")
        || (kind == "key" && event != "up")
    {
        session.setAttention(None);
    }
    Ok(())
}

/// 人工标签页切换、新建与关闭操作；调用方已持有会话动作队列。
pub(super) async fn manualTab(session: &Session, input: &Value) -> Result<(), HostFailure> {
    match input["type"].as_str().unwrap_or_default() {
        "selectTab" => {
            let tabId = input["tabId"]
                .as_str()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| invalid("tabId 缺失"))?;
            session.activate(tabId).await?;
        }
        "newTab" => {
            openNewTab(session).await?;
        }
        "closeTab" => {
            let tabId = input["tabId"]
                .as_str()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| invalid("tabId 缺失"))?;
            closeTab(session, tabId).await?;
        }
        _ => return Err(invalid("不支持的标签页操作")),
    }
    session.setAttention(None);
    Ok(())
}
