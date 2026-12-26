import UIKit

/// 远程 TUI 的模型目录与思考强度（HD2），规则与桌面 `packages/harness/src/cc/ccSession.ts` 相同：
/// 没在这台主机上见过 `/model` 选择器时用缺省列表，切换后记下选择器列出的选项。
enum TuiModels {
    struct Choice {
        let value: String
        let label: String
        let detail: String
    }

    static let allEfforts = ["low", "medium", "high", "xhigh", "max"]

    private static let claude = [
        Choice(value: "Default", label: "默认", detail: "按 Claude Code 自己的默认模型"),
        Choice(value: "Opus", label: "Opus", detail: "复杂工作与日常任务"),
        Choice(value: "Fable", label: "Fable", detail: "最难的问题"),
        Choice(value: "Sonnet", label: "Sonnet", detail: "简单任务更省"),
        Choice(value: "Haiku", label: "Haiku", detail: "最快的简短回答")
    ]
    private static let agy = [
        Choice(value: "Default", label: "默认", detail: "按 Antigravity 自己的默认模型"),
        Choice(value: "Gemini 4 Neon", label: "Gemini 4 Neon", detail: "均衡且强劲的默认主力"),
        Choice(value: "Gemini 4 Carbon", label: "Gemini 4 Carbon", detail: "轻量快速"),
        Choice(value: "Gemini 4 Hydrogen", label: "Gemini 4 Hydrogen", detail: "高性价比快速响应"),
        Choice(value: "Orchestrator", label: "Orchestrator", detail: "多步规划编排"),
        Choice(value: "Claude Opus 5.5", label: "Claude Opus 5.5", detail: "复杂任务与深度推理"),
        Choice(value: "Claude Sonnet 5.5", label: "Claude Sonnet 5.5", detail: "日常编码均衡高效")
    ]
    private static let modeLabels = ["default": "逐项确认", "acceptEdits": "自动接受编辑", "plan": "计划模式",
                                     "bypassPermissions": "跳过确认", "auto": "自动模式"]

    private static func key(_ api: API, _ hostId: String, _ kernel: HarnessKernel) -> String {
        "coda.harness.tuiModels." + (api.device ?? "") + "." + hostId + "." + kernel.adapter
    }

    private static func matches(_ text: String, _ pattern: String) -> Bool {
        text.range(of: pattern, options: [.regularExpression, .caseInsensitive]) != nil
    }

    static func isDefault(_ value: String) -> Bool {
        value.trimmed.isEmpty || matches(value.trimmed, #"^(default|默认)\b"#)
    }

    static func modeLabel(_ mode: String) -> String { modeLabels[mode] ?? mode }

    /// 选择器选项行 → 名称与说明（两个以上空格分隔，去掉当前项的 `✔` 或 `(current)`）。
    static func parse(_ line: String) -> Choice {
        var name = line, detail = ""
        if let gap = line.range(of: #"\s{2,}"#, options: .regularExpression) {
            name = String(line[..<gap.lowerBound])
            detail = String(line[gap.upperBound...]).replacingOccurrences(of: #"\s{2,}"#, with: "  ", options: .regularExpression).trimmed
        }
        let value = name.replacingOccurrences(of: #"\s*✔$"#, with: "", options: .regularExpression).trimmed
        if matches(detail, #"^\(current\)$"#) { detail = "" }
        return Choice(value: value, label: matches(value, #"^default\b"#) ? "默认" : value, detail: detail)
    }

    static func choices(_ api: API, hostId: String, kernel: HarnessKernel) -> [Choice] {
        if kernel == .tuiCodex { return [] }
        let fallback = kernel == .tuiAgy ? agy : claude
        guard !hostId.isEmpty, let lines = UserDefaults.standard.stringArray(forKey: key(api, hostId, kernel)),
              !lines.isEmpty else { return fallback }
        return lines.map(parse)
    }

    static func remember(_ lines: [String], api: API, hostId: String, kernel: HarnessKernel) {
        guard !lines.isEmpty, !hostId.isEmpty else { return }
        UserDefaults.standard.set(lines, forKey: key(api, hostId, kernel))
    }

    /// 比较用的模型键：去掉日期、强度后缀与 `claude-` 前缀，只留字母数字。
    static func modelKey(_ value: String, kernel: HarnessKernel) -> String {
        if isDefault(value) { return "default" }
        var cleaned = value.trimmed.lowercased()
            .replacingOccurrences(of: #"-\d{8}$"#, with: "", options: .regularExpression)
            .replacingOccurrences(of: #"-(?:low|medium|high|xhigh|max)$"#, with: "", options: .regularExpression)
        if cleaned.contains("orchestrator") { return "orchestrator" }
        if kernel != .tuiAgy, cleaned.hasPrefix("claude-") { cleaned.removeFirst(7) }
        let key = cleaned.replacingOccurrences(of: "[^a-z0-9]", with: "", options: .regularExpression)
        return key.isEmpty ? "default" : key
    }

    /// 选择器名称、别名与模型全名是否指同一个模型：键相同，或一方是另一方的开头。
    static func same(_ a: String, _ b: String, kernel: HarnessKernel) -> Bool {
        let x = modelKey(a, kernel: kernel), y = modelKey(b, kernel: kernel)
        return x == y || (x != "default" && y != "default" && (x.hasPrefix(y) || y.hasPrefix(x)))
    }

    /// 模型支持的思考强度（空表示不能调节）。
    static func efforts(_ model: String, kernel: HarnessKernel) -> [String] {
        let key = modelKey(model, kernel: kernel)
        switch kernel {
        case .tuiCodex:
            return []
        case .tuiAgy:
            if key == "orchestrator" || key.contains("haiku") { return [] }
            if key.contains("carbon") || key.contains("opus") || key.contains("sonnet") { return ["low", "medium", "high"] }
            return ["low", "medium", "high", "xhigh"]
        default:
            return key.contains("haiku") ? [] : allEfforts
        }
    }

    /// 启动参数 `--model`：Claude Code 取别名（`Opus 5.5` → `opus`，1M 上下文加 `[1m]`），Antigravity 转成 slug。
    static func launchModel(_ value: String, kernel: HarnessKernel) -> String? {
        let text = value.trimmed
        let word = text.split(whereSeparator: \.isWhitespace).first.map { $0.lowercased() } ?? ""
        if word.isEmpty || word == "default" || word == "默认" { return nil }
        if kernel == .tuiAgy {
            let lower = text.lowercased()
            if lower == "orchestrator" || lower.hasPrefix("orchestrator ") { return "gemini-pro-orchestrator" }
            if matches(text, #"^[a-z0-9._-]+$"#) {
                return lower.replacingOccurrences(of: #"-(?:low|medium|high|xhigh|max)$"#, with: "", options: .regularExpression)
            }
            let slug = lower.replacingOccurrences(of: #"[.\s]+"#, with: "-", options: .regularExpression)
                .replacingOccurrences(of: "[^a-z0-9-]", with: "", options: .regularExpression)
                .replacingOccurrences(of: "-+", with: "-", options: .regularExpression)
                .trimmingCharacters(in: CharacterSet(charactersIn: "-"))
            return slug.nilIfEmpty
        }
        if matches(text, #"^[a-z0-9.\-_]+(\[1m\])?$"#) { return text.lowercased() }
        guard word.range(of: #"^[a-z0-9.\-_]+$"#, options: .regularExpression) != nil else { return nil }
        return matches(text, #"\b1m\b"#) ? word + "[1m]" : word
    }

    /// 状态条上的模型名：`claude-opus-5-5` → `Opus 5.5`（agy 保留 `Claude` 前缀）、`gemini-4-neon-high` → `Gemini 4 Neon`。
    static func label(_ model: String, kernel: HarnessKernel) -> String {
        guard !model.isEmpty else { return "" }
        if matches(model, #"^default\b"#) { return "默认" }
        if matches(model, #"^gemini-pro-orchestrator\b"#) { return "Orchestrator" }
        if matches(model, "^gemini-") {
            let stripped = model.replacingOccurrences(of: #"-(?:low|medium|high|xhigh|max)$"#, with: "", options: [.regularExpression, .caseInsensitive])
            return stripped.split(separator: "-").map { $0.prefix(1).uppercased() + $0.dropFirst() }.joined(separator: " ")
        }
        guard model.hasPrefix("claude-") else { return model }
        let cleaned = String(model.dropFirst(7))
            .replacingOccurrences(of: #"-\d{8}$"#, with: "", options: .regularExpression)
            .replacingOccurrences(of: #"-(?:low|medium|high|xhigh|max)$"#, with: "", options: [.regularExpression, .caseInsensitive])
        let parts = cleaned.split(separator: "-").map(String.init)
        guard let family = parts.first else { return model }
        let version = parts.dropFirst().joined(separator: ".")
        let short = family.prefix(1).uppercased() + family.dropFirst() + (version.isEmpty ? "" : " " + version)
        return kernel == .tuiAgy ? "Claude " + short : short
    }
}

/// 远程 TUI 会话（HD2）：会话记录与实时层由电脑整理成消息，发送、作答与切换都按真人输入写进远端终端。
/// 控制权与这个终端的原始终端页共用，电脑在中栏发送或敲键时随时收回。
final class TuiPage: ConversationPage {
    override var compactSteps: Bool { true }
    let relay: HarnessRelay
    let kernel: HarnessKernel
    private(set) var control: SessionControl
    private var connected = false
    private var waiting = false
    /// 切换模型、强度或权限时，电脑会短暂打开终端里的选择面板：不当成要回答的对话框，最后一份状态留到切完再显示。
    private var configuring = false
    private var held: Record?
    private var resuming = false
    private var ended = false
    private var dialogOpen = false
    private var panelDialog: Record = [:]
    private weak var panelPage: TuiPanelPage?
    private var suggestion = ""
    private var canBackground = false
    private var contextTokens = 0
    /// 屏幕上排队中的消息，撤回后放回输入框。
    private var queued: [String] = []
    private var agentState = ""
    private var terminalId = ""
    private var hostId = ""
    private var model = ""
    private var effort = ""
    private var mode = ""
    /// 会话已结束时另选的模型与思考强度，继续会话时按它启动。
    private var nextLaunch: (model: String, effort: String, from: String)?
    /// 续接已结束的会话后、CLI 空闲时再发的消息。
    private var pendingSend: (id: UUID, text: String, files: [Attachment])?
    private var tasks: [Record] = []
    private var background: [String] = []
    private var input: HarnessInput!
    private var connection = 0
    private var notice = ""
    private var pendingView: Record?
    private let heading = HeadingButton(type: .system)
    private var handBack: UIBarButtonItem!
    private var moreItem: UIBarButtonItem!
    /// 快照之前已翻出的消息，`cursor` 是继续往前翻的位置（空为到头）。
    private var older: [Record] = []
    private var recent: [Record] = []
    private var cursor: NSNumber?
    private var paging = false { didSet { paging ? pageSpinner.startAnimating() : pageSpinner.stopAnimating() } }
    private let pageSpinner = UIActivityIndicatorView(style: .medium)
    /// 更早的工具与思考按所在那一页读取全文。
    private var pages: [String: NSNumber] = [:]
    private var terminalItem: UIBarButtonItem!
    override var allowAppend: Bool { !waiting && !ended && !dialogOpen }
    override var hasInput: Bool { (super.hasInput || !(input?.isEmpty ?? true)) && !waiting && !configuring && pendingSend == nil }

    init(_ relay: HarnessRelay, _ scope: RelayScope, title: String, kernel: HarnessKernel, snapshot: Record? = nil) {
        self.relay = relay
        self.kernel = kernel
        control = SessionControl(relay, scope)
        pendingView = snapshot
        super.init(relay.api)
        avatar = kernel.logoName
        self.title = title
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        pageSpinner.translatesAutoresizingMaskIntoConstraints = false
        pageSpinner.backgroundColor = .secondarySystemBackground
        pageSpinner.layer.cornerRadius = 16
        view.addSubview(pageSpinner)
        NSLayoutConstraint.activate([
            pageSpinner.widthAnchor.constraint(equalToConstant: 32), pageSpinner.heightAnchor.constraint(equalToConstant: 32),
            pageSpinner.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            pageSpinner.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 8)
        ])
        prepareHeading(heading, in: self) { [weak self] in
            guard let self, canWrite, !busy, !resuming else { return [] }
            return try await modelActions()
        }
        handBack = UIBarButtonItem(title: "交还", primaryAction: touchAction(.stop) { [weak self] _ in self?.control.release() })
        moreItem = UIBarButtonItem(image: icon("ellipsis.circle"),
                                   menu: UIMenu(children: [UIDeferredMenuElement.uncached { [weak self] done in done(self?.moreActions() ?? []) }]))
        moreItem.accessibilityLabel = "更多"
        terminalItem = buttonItem("terminal", "打开终端") { [weak self] in self?.openTerminal() }
        input = HarnessInput(page: self, directory: control.scope.directory)
        input.changed = { [weak self] in self?.updateActions() }
        input.panels = { [weak self] in
            guard let self else { return [] }
            var items = [touchAction(title: "Git 变更", image: icon("arrow.triangle.branch")) { [weak self] _ in
                guard let self else { return }
                push(gitChangesPage(relay, directory: control.scope.directory))
            }]
            if !terminalId.isEmpty {
                items.append(touchAction(title: "打开终端", image: icon("terminal")) { [weak self] _ in self?.openTerminal() })
            }
            return items
        }
        let kernel = kernel
        input.commands = { TuiCommands.list(kernel) }
        input.plainCommands = true
        input.install()
        canWrite = false
        bind()
        showControl()
        if let pendingView { apply(pendingView) }
        refreshHeading()
        NotificationCenter.default.addObserver(self, selector: #selector(pause),
                                               name: UIApplication.didEnterBackgroundNotification, object: nil)
    }

    private func bind() {
        control.changed = { [weak self] active, reason in
            guard let self else { return }
            notice = active ? "" : reason
            showControl()
        }
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        if liveTask == nil { beginWatch() }
    }
    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        stopWatching()
    }
    @objc private func pause() { stopWatching() }

    override func stopWatching() {
        connected = false
        connection += 1
        control.release()
        super.stopWatching()
    }
    override func resume() { if viewIfLoaded?.window != nil { beginWatch() } }

    private func beginWatch() {
        liveTask?.cancel()
        connection += 1
        let relay = relay
        let scope = control.scope
        liveTask = Task { [weak self] in
            do {
                let state = try await relay.call(scope, .open)
                self?.apply(state)
                while self != nil && !Task.isCancelled {
                    var seq = 0
                    var messages: [Record] = []
                    do {
                        try await relay.watch(scope) { [weak self] e in
                            guard let self else { throw CancellationError() }
                            var view = e.object("session")
                            guard view.text("sessionId") == scope.sessionId else { throw ServiceError("会话已变化", status: 409) }
                            switch e.text("type") {
                            case "snapshot": messages = view.rows("messages")
                            case "sessionDelta":
                                let count = e.number("preserve")
                                guard e.number("seq") == seq + 1, count > 0, count <= messages.count else {
                                    throw ServiceError("正在重新同步会话")
                                }
                                messages = Array(messages.prefix(count)) + view.rows("messages")
                                view["messages"] = messages
                            default: return
                            }
                            seq = e.number("seq")
                            self.apply(view)
                        }
                    } catch let error as ServiceError where ![401, 403, 404, 409].contains(error.status) {
                        self?.setStatus(error.localizedDescription)
                    }
                    self?.disconnected("正在恢复跟看…")
                    try await Task.sleep(for: .seconds(2))
                }
            } catch is CancellationError {
            } catch { self?.disconnected(error.localizedDescription) }
        }
    }

    private func disconnected(_ reason: String) {
        connected = false
        connection += 1
        control.release(reason)
        notice = "连接中断"
        canWrite = false
        busy = false
        showControl()
        setStatus(reason)
    }

    private func showControl() {
        guard isViewLoaded else { return }
        var items: [UIBarButtonItem] = []
        if kernel != .tuiCodex || !agents.isEmpty { items.append(moreItem) }
        if !terminalId.isEmpty || ended { items.append(terminalItem) }
        heading.limit = headingLimit(in: self, icons: items.count, handBack: control.active)
        if control.active { items.append(handBack) }
        navigationItem.rightBarButtonItems = items
        if navigationItem.prompt != notice.nilIfEmpty { navigationItem.prompt = notice.nilIfEmpty }
    }

    private func refreshHeading() {
        guard isViewLoaded else { return }
        let parts = [kernel.name, TuiModels.label(model, kernel: kernel), effort.isEmpty ? "" : HarnessEffort.label(effort)]
        applyHeading(heading, title: title ?? "远程会话", subtitle: parts.filter { !$0.isEmpty }.joined(separator: " · "))
    }

    /// 终端上的对话框 → 卡片。信任目录、登录与引导类只在终端里处理。
    private func card(_ dialog: Record) -> Record {
        let kind = dialog.text("kind")
        var q: Record = [
            "callId": dialog.text("fingerprint"),
            "fingerprint": dialog.text("fingerprint"),
            "title": kind == "permission" ? "需要授权" : "需要选择",
            "question": dialog.text("title"),
            "options": (dialog["options"] as? [String]) ?? [],
            "permission": kind == "permission"
        ]
        q["actions"] = dialog["actions"]
        q["picker"] = dialog["picker"]
        if ["trust", "signIn", "onboarding"].contains(kind) {
            q["terminalOnly"] = true
        } else if dialog.flag("keypad") || dialog["details"] != nil {
            // 每按一次键画面都会变：卡片编号固定，面板持续刷新
            q["callId"] = "live:panel"
            q["panel"] = true
            if !(dialog.rows("screen").isEmpty && (dialog["screen"] as? [String])?.isEmpty ?? true) {
                q["title"] = "终端面板"
                q["question"] = TuiPanelPage.text(dialog, limit: 8)
            }
        }
        return q
    }

    private func apply(_ view: Record) {
        guard view.text("sessionId") == control.scope.sessionId else { return }
        if let id = view.text("movedTo").nilIfEmpty, id != control.scope.sessionId { follow(id); return }
        pendingView = nil
        let initial = !connected
        connected = true
        // 重连后的首个快照：断线提示作废。
        if initial, notice == "连接中断" { notice = "" }
        ended = view.flag("ended")
        terminalId = view.text("terminalId")
        hostId = view.text("hostId")
        agentState = view.text("state")
        model = view.text("model")
        effort = view.text("effort").lowercased()
        // 刚续接时会话记录里还是旧模型，回复后才更新，此前先显示所选的。
        if let next = nextLaunch {
            if ended || model == next.from { (model, effort) = (next.model, next.effort) } else { nextLaunch = nil }
        }
        mode = view.text("mode")
        if ended { control.release() }
        title = view.text("title", title ?? "远程会话")
        held = view
        let dialog = configuring ? [:] : view.object("dialog")
        dialogOpen = !dialog.isEmpty
        panelDialog = dialog
        if let panelPage {
            if dialogOpen, card(dialog).flag("panel") { panelPage.update(dialog) }
            else if !panelPage.isBeingDismissed { panelPage.dismiss(animated: true) }
        }
        busy = view.flag("running") || dialogOpen
        canWrite = true
        splice(view)
        lines = Line.history(older + recent)
        if configuring {
            setStatus("正在切换…", .running)
        } else if dialogOpen {
            let q = card(dialog)
            lines.append(.prompt(q))
            setStatus(q.flag("terminalOnly") ? "请在终端里处理" : "等你处理…", .asking)
        } else if ended {
            setStatus(pendingSend == nil ? "会话已结束，发送即可继续" : "正在继续会话…")
        } else if agentState == "starting" {
            setStatus("正在启动…", .running)
        } else if let spinner = view.text("spinner").nilIfEmpty {
            setStatus(spinner, .writing)
        } else {
            setStatus(busy ? "正在执行…" : "", .running)
        }
        modelButton.isHidden = kernel == .tuiCodex
        showModel(model, title: TuiModels.label(model, kernel: kernel).nilIfEmpty ?? "默认模型")
        tasks = view.rows("tasks")
        background = (view["background"] as? [String]) ?? []
        suggestion = view.text("suggestion")
        canBackground = view.flag("canBackground")
        contextTokens = view.number("contextTokens")
        queued = view.rows("messages").filter { $0.flag("queued") }.map { $0.text("text") }
        let terminal: (() -> Void)? = terminalId.isEmpty ? nil : { [weak self] in self?.openTerminal() }
        var dock = [HarnessInput.taskRow(tasks, background: background, openTerminal: terminal) { [weak self] in self?.run("/tasks") }].compactMap { $0 }
        if let hint = suggestion.nilIfEmpty, !busy, field.text.isEmpty {
            dock.append(.init(symbol: "sparkles", title: hint, menu: [
                touchAction(title: "填入输入框", image: icon("text.insert")) { [weak self] _ in
                    guard let self else { return }
                    field.text = hint
                    textViewDidChange(field)
                    field.becomeFirstResponder()
                },
                touchAction(title: "直接发送", image: icon("arrow.up")) { [weak self] _ in self?.run(hint) }
            ]))
        }
        input.showDock(dock)
        input.attachable = !ended
        showControl()
        refreshHeading()
        render(initial)
        // 工作中发送也会进 CLI 原生队列；只等启动和对话框。
        if let next = pendingSend, !ended, !resuming, !configuring, !dialogOpen, agentState == "idle" || agentState == "working" {
            pendingSend = nil
            deliver(next.text, next.files)
        }
    }

    /// 电脑只下发最近一段，长会话会从开头舍弃：已翻出更早消息时把舍弃的部分接到后面，不留空档。
    private func splice(_ view: Record) {
        let next = view.rows("messages")
        let start = view["before"] as? NSNumber
        defer { recent = next }
        guard !older.isEmpty else { cursor = start; return }
        let known = older + recent
        if let first = next.first?.text("id"), let index = known.firstIndex(where: { $0.text("id") == first }) {
            older = Array(known[..<index])
        } else {
            older = []
            pages = [:]
            cursor = start
        }
    }

    override func loadEarlier() {
        guard !paging, connected, let before = cursor else { return }
        paging = true
        let scope = control.scope
        performTask(feedbackOnError: false) { [weak self] in
            guard let self else { return }
            defer { paging = false }
            let page = try await relay.call(scope, .history, ["before": before])
            // 手指还按着时插入会让列表跳走，等松手再接上。
            while table.isTracking { try await Task.sleep(for: .milliseconds(50)) }
            guard scope.sessionId == control.scope.sessionId, cursor == before else { return }
            let rows = page.rows("messages")
            for row in rows {
                for part in row.rows("parts") { pages[part.object("tool").text("id")] = before }
            }
            older = rows + older
            cursor = page["before"] as? NSNumber
            let history = Line.history(older + recent), tail = lines.filter { $0.question != nil }
            lines = history + tail
            renderAbove()
        }
    }

    /// 会话记录里出现过的子代理。
    private var agents: [(id: String, title: String)] {
        var seen = Set<String>()
        return lines.flatMap(\.calls).compactMap { call in
            guard let id = call.text("agentId").nilIfEmpty, seen.insert(id).inserted else { return nil }
            return (id, call.object("args").text("description", call.text("title", "子代理")))
        }
    }

    private func moreActions() -> [UIMenuElement] {
        var items: [UIMenuElement] = []
        if canBackground {
            items.append(touchAction(title: "转到后台运行", image: icon("arrow.down.right.square")) { [weak self] _ in
                self?.performTask { [weak self] in
                    guard let self else { return }
                    apply(try await control.send(.cancel, ["background": true]))
                }
            })
        }
        if !queued.isEmpty, kernel == .claudeCode {
            items.append(touchAction(title: "撤回排队的消息", image: icon("arrow.uturn.backward")) { [weak self] _ in self?.recallQueued() })
        }
        if kernel != .tuiCodex {
            items.append(touchAction(title: "账号额度", image: icon("chart.bar")) { [weak self] _ in
                guard let self else { return }
                push(QuotaPage(relay, control.scope, name: kernel.name))
            })
            if contextTokens > 0, let last = items.last as? UIAction {
                last.subtitle = "上下文已用 \(contextTokens.formatted(.number.notation(.compactName)))"
            }
        }
        let agents = agents
        if !agents.isEmpty {
            items.append(UIMenu(title: "子代理", image: icon("person.2"), children: agents.reversed().map { agent in
                touchAction(title: agent.title) { [weak self] _ in self?.openAgent(agent.id, agent.title) }
            }))
        }
        return items
    }

    private func openAgent(_ id: String, _ title: String) {
        push(SubagentPage(relay, control.scope, agent: id, title: title, avatar: avatar))
    }

    override func messageActions(for line: Line) -> [UIMenuElement] {
        if line.note == "排队中", kernel == .claudeCode {
            return [touchAction(title: "撤回排队的消息", image: icon("arrow.uturn.backward")) { [weak self] _ in self?.recallQueued() }]
        }
        return line.calls.compactMap { call in
            guard let id = call.text("agentId").nilIfEmpty else { return nil }
            let title = call.object("args").text("description", "子代理")
            return touchAction(title: "查看「\(title)」", image: icon("person.2")) { [weak self] _ in self?.openAgent(id, title) }
        }
    }

    override var conversationContext: String { "\(connection)" }

    override func updateActions() {
        super.updateActions()
        if configuring || resuming { modelButton.isEnabled = false }
        terminalItem?.isEnabled = canWrite && !resuming
        input?.setEnabled(canWrite && !waiting && !resuming)
    }

    override func restrictedAction(_ card: Record) -> (() -> Void)? {
        if card.flag("panel") { return { [weak self] in self?.openPanel() } }
        return card.flag("terminalOnly") ? { [weak self] in self?.openTerminal() } : nil
    }

    override func questionRestriction(_ card: Record) -> String? {
        card.flag("terminalOnly") ? "请在终端里处理" : card.flag("panel") ? "选项、按键与输入" : super.questionRestriction(card)
    }

    /// 模型按钮与标题菜单：思考强度、权限模式（Claude Code）与模型，都只改本会话。
    override func modelActions() async throws -> [UIMenuElement] {
        guard canWrite, !busy, !resuming, kernel != .tuiCodex else { return [] }
        let context = conversationContext
        var settings: [UIMenuElement] = []
        let levels = TuiModels.efforts(model, kernel: kernel)
        if !levels.isEmpty {
            let current = effort
            settings.append(UIMenu(title: "思考强度", subtitle: HarnessEffort.label(current), image: icon("brain"), options: .singleSelection,
                                   children: levels.map { level in
                                       touchAction(.selection, title: HarnessEffort.label(level), state: level == current ? .on : .off) { [weak self] _ in
                                           guard let self, context == conversationContext, level != current else { return }
                                           configure(["effort": level])
                                       }
                                   }))
        }
        if kernel != .tuiCodex, !mode.isEmpty, !ended {
            var modes = ["default", "acceptEdits", "plan", "auto"]
            if !modes.contains(mode) { modes.append(mode) }
            let current = mode
            settings.append(UIMenu(title: "权限模式", subtitle: TuiModels.modeLabel(current), image: icon("checkmark.shield"),
                                   options: .singleSelection, children: modes.map { item in
                                       touchAction(.selection, title: TuiModels.modeLabel(item), state: item == current ? .on : .off) { [weak self] _ in
                                           guard let self, context == conversationContext, item != current else { return }
                                           configure(["mode": item])
                                       }
                                   }))
        }
        var menu: [UIMenuElement] = settings.isEmpty ? [] : [UIMenu(options: .displayInline, children: settings)]
        var choices = TuiModels.choices(api, hostId: hostId, kernel: kernel)
        if kernel == .tuiAgy { choices.removeAll { TuiModels.isDefault($0.value) } }
        if !choices.isEmpty {
            let current = model
            menu.append(UIMenu(options: [.displayInline, .singleSelection], children: choices.map { choice in
                let selected = !current.isEmpty && TuiModels.same(choice.value, current, kernel: kernel)
                let action = touchAction(.selection, title: choice.label, image: ModelIcon.image(for: choice.value),
                                         state: selected ? .on : .off) { [weak self] _ in
                    guard let self, context == conversationContext, !selected else { return }
                    configure(["model": choice.value])
                }
                action.subtitle = choice.detail.nilIfEmpty
                return action
            }))
        }
        return menu
    }

    /// 结束的会话没有终端可切：先记下选择并显示出来。
    private func chooseNext(_ input: Record) {
        let was = model
        if let value = input["model"] as? String { model = value }
        if let value = input["effort"] as? String { effort = value }
        if !TuiModels.efforts(model, kernel: kernel).contains(effort) { effort = "" }
        nextLaunch = (model, effort, nextLaunch?.from ?? was)
        showModel(model, title: TuiModels.label(model, kernel: kernel).nilIfEmpty ?? "默认模型")
        refreshHeading()
    }

    private func configure(_ input: Record) {
        if ended {
            if canWrite, !busy, !resuming { chooseNext(input) }
            return
        }
        nextLaunch = nil
        let context = conversationContext
        guard canWrite, !busy, !ended, !configuring else { return }
        configuring = true
        setStatus("正在切换…", .running)
        updateActions()
        performTask { [weak self] in
            guard let self else { return }
            var outcome: Record?
            defer {
                configuring = false
                // 途中重连过的以重连后收到的为准。
                if connected, let view = (context == conversationContext ? outcome : nil) ?? held { apply(view) }
                updateActions()
            }
            let view = try await control.send(.config, input)
            outcome = view
            if let lines = view.object("outcome")["models"] as? [String] {
                TuiModels.remember(lines, api: api, hostId: hostId, kernel: kernel)
            }
        }
    }

    override func submit() {
        guard canWrite, !waiting, !resuming, hasInput, !input.importing else { return }
        TouchFeedback.play(.press)
        let text = field.text ?? ""
        let files = input.files
        if ended { reopen(sending: (text, files)) } else { deliver(text, files) }
    }

    /// 工作中发送按 CLI 原生排队处理。附件先写进电脑工程，再由电脑传到远端并把路径写进输入框。
    /// 草稿留在输入框里，送达后才清空。
    private func deliver(_ text: String, _ files: [Attachment], clear: Bool = false) {
        waiting = true
        updateActions()
        let queue = busy
        performTask { [self] in
            defer { waiting = false; updateActions() }
            var body: Record = ["text": text, "queue": queue, "clearPrompt": clear]
            let attachments = try await input.upload(files)
            if !attachments.isEmpty { body["attachments"] = attachments }
            let view: Record
            do { view = try await control.send(.prompt, body) } catch let error as ServiceError
                where !clear && error.details.object("data").text("code") == "PROMPT_NOT_EMPTY" {
                confirmClear(text, files)
                return
            }
            if field.text == text { field.text = ""; textViewDidChange(field) }
            input.clear(files)
            apply(view)
        }
    }

    /// 终端输入框里留着半句话（可能是在电脑上打的）：由用户决定清掉还是去终端看。
    private func confirmClear(_ text: String, _ files: [Attachment]) {
        let alert = UIAlertController(title: "终端输入框里有未发送的文字", message: nil, preferredStyle: .alert)
        alert.addAction(dialogAction(title: "清空后发送", style: .destructive) { [weak self] _ in self?.deliver(text, files, clear: true) })
        alert.addAction(dialogAction(title: "去终端", style: .default) { [weak self] _ in self?.openTerminal() })
        alert.addAction(dialogAction(title: "取消", style: .cancel))
        present(alert, animated: true)
    }

    /// 不经输入框直接发送一条（命令或建议），不动已写的草稿。
    private func run(_ text: String) {
        guard canWrite, !waiting, !resuming, !ended else { return }
        deliver(text, [])
    }

    /// 已结束的会话先在远端续接：有草稿就等 CLI 空闲后发出，没有则直接打开终端。
    /// 续接可能换了会话编号，随之换成新的控制与订阅。
    private func reopen(sending draft: (text: String, files: [Attachment])? = nil) {
        resuming = true
        waiting = true
        updateActions()
        setStatus("正在继续会话…", .running)
        performTask { [self] in
            var done = false
            defer {
                resuming = false
                waiting = false
                if !done, connected, let held { apply(held) }
                updateActions()
            }
            var options: Record = ["resume": true]
            if let nextLaunch {
                options["model"] = TuiModels.launchModel(nextLaunch.model, kernel: kernel) ?? ""
                options["effort"] = nextLaunch.effort
            }
            let view = try await relay.call(control.scope, .open, options)
            let id = view.text("sessionId")
            if !id.isEmpty, id != control.scope.sessionId {
                stopWatching()
                var scope = control.scope
                scope.sessionId = id
                control = SessionControl(relay, scope)
                bind()
            }
            let token = UUID()
            if let draft { pendingSend = (token, draft.text, draft.files) }
            done = true
            apply(view)
            beginWatch()
            if draft != nil { expirePending(token) } else if !ended { openTerminal() }
        }
    }

    /// 续接后 CLI 迟迟没就绪（停在登录或无法识别的画面）：不再等，草稿留在输入框，可以再发或去终端处理。
    private func expirePending(_ id: UUID) {
        Task { [weak self] in
            try? await Task.sleep(for: .seconds(45))
            guard let self, pendingSend?.id == id else { return }
            pendingSend = nil
            setStatus(ended ? "会话已结束，发送即可继续" : "会话还没就绪，消息未发出")
            updateActions()
        }
    }

    override func stopTurn() {
        performTask { [control] in try await control.send(.cancel) }
    }

    private func openPanel() {
        guard dialogOpen, presentedViewController == nil else { return }
        TouchFeedback.play(.tap)
        let page = TuiPanelPage(panelDialog, send: { [weak self] input in
            guard let self else { return }
            apply(try await control.send(.answer, input))
        }, openTerminal: { [weak self] in self?.openTerminal() })
        panelPage = page
        let nav = UINavigationController(rootViewController: page)
        nav.sheetPresentationController?.detents = [.large()]
        present(nav, animated: true)
    }

    /// `/clear`、`/new`、`/resume` 让终端换了会话：控制与订阅跟过去，旧会话留在列表里。
    private func follow(_ id: String) {
        stopWatching()
        var scope = control.scope
        scope.sessionId = id
        control = SessionControl(relay, scope)
        bind()
        older = []
        recent = []
        pages = [:]
        cursor = nil
        title = "新对话"
        SessionCache.expire(relay, scope.directory)
        beginWatch()
    }

    private func recallQueued() {
        let texts = queued
        guard !texts.isEmpty else { return }
        performTask { [weak self] in
            guard let self else { return }
            let view = try await control.send(.cancel, ["recall": true])
            field.text = (texts + [field.text ?? ""]).filter { !$0.isEmpty }.joined(separator: "\n")
            textViewDidChange(field)
            apply(view)
        }
    }

    private func openTerminal() {
        if ended {
            if canWrite, !waiting, !resuming { reopen() }
            return
        }
        guard !terminalId.isEmpty else { return }
        push(TerminalPage(relay, RelayScope(vendor: "terminal", directory: "", sessionId: terminalId), title: title ?? kernel.name))
    }

    override func askQuestion(_ q: Record, reply: @escaping (Record) -> Void) {
        let alert = UIAlertController(title: q.text("title"), message: q.text("question"), preferredStyle: .alert)
        for (index, name) in ((q["options"] as? [String]) ?? []).enumerated() {
            let reject = q.flag("permission") && (name.lowercased().hasPrefix("no") || name.hasPrefix("拒绝"))
            alert.addAction(dialogAction(title: name, style: reject ? .destructive : .default) { [weak self] _ in
                // 需要打字的选项没有数字键，到终端里作答。
                let typed = q.text("picker") != "model" && (index >= 9 || ["type something", "chat about this"].contains { name.lowercased().hasPrefix($0) })
                typed ? self?.openTerminal() : reply(["option": index])
            })
        }
        for action in q.rows("actions") {
            let key = action.text("key")
            alert.addAction(dialogAction(title: action.text("label", key), style: .default) { _ in reply(["key": key]) })
        }
        alert.addAction(dialogAction(title: "稍后", style: .cancel))
        present(alert, animated: true)
    }

    override func toolDetail(_ id: String) async throws -> Record {
        var body: Record = ["id": id]
        body["before"] = pages[id]
        return try await control.relay.call(control.scope, .detail, body)
    }

    override func openFile(_ file: Record) { showError(ServiceError("远程主机上的文件请在终端里查看")) }

    override func answer(_ q: Record, _ input: Record) async throws {
        var response = input
        response["fingerprint"] = q.text("fingerprint")
        apply(try await control.send(.answer, response))
    }
}
