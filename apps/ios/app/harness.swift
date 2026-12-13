import UIKit

typealias RelayScope = HarnessSessionAddress

extension HarnessSessionAddress {
    static let global = Self(vendor: "", directory: "", sessionId: "")

    func envelope(_ ticket: String, _ action: RelayAction, _ input: Record = [:], _ epoch: String? = nil) throws -> Record {
        var fields = try self.fields()
        fields["ticket"] = ticket
        fields["action"] = action.rawValue
        fields["input"] = input
        fields["epoch"] = epoch
        return fields
    }
}

@MainActor
struct HarnessRelay {
    let api: API
    let ticket: String
    func call(_ scope: RelayScope, _ action: RelayAction, _ input: Record = [:], epoch: String? = nil) async throws -> Record {
        try await api.json(.harnessRelayCommand, scope.envelope(ticket, action, input, epoch))
    }
    func watch(_ scope: RelayScope, event: @escaping (Record) throws -> Void) async throws {
        try await api.stream(.harnessRelayEvents, scope.envelope(ticket, .events), event: event)
    }
}

@MainActor
final class SessionControl {
    let relay: HarnessRelay
    let scope: RelayScope
    private(set) var epoch: String?
    private var heartbeat: Task<Void, Never>?
    private var acquiring = false
    private var version = UUID()
    var changed: ((Bool, String) -> Void)?
    var active: Bool { epoch != nil }

    init(_ relay: HarnessRelay, _ scope: RelayScope) {
        self.relay = relay
        self.scope = scope
        NotificationCenter.default.addObserver(self, selector: #selector(background), name: UIApplication.didEnterBackgroundNotification, object: nil)
    }
    deinit { heartbeat?.cancel() }
    @objc private func background() { release() }

    func take() async throws {
        guard !acquiring, epoch == nil else { return }
        acquiring = true
        let token = version
        defer { acquiring = false }
        let response = try await relay.call(scope, .take)
        guard let id = response.text("epoch").nilIfEmpty else { throw ServiceError("电脑未授予控制权") }
        guard token == version, UIApplication.shared.applicationState == .active else {
            _ = try? await relay.call(scope, .release, epoch: id)
            return
        }
        epoch = id
        changed?(true, "此设备控制中")
        heartbeat = Task { [weak self, relay, scope] in
            while !Task.isCancelled {
                do {
                    try await Task.sleep(for: .seconds(7))
                    _ = try await relay.call(scope, .heartbeat, epoch: id)
                } catch {
                    if self?.epoch == id { self?.release(error.localizedDescription) }
                    return
                }
            }
        }
    }

    func release(_ reason: String = "跟看中") {
        version = UUID()
        let old = epoch
        epoch = nil
        heartbeat?.cancel()
        heartbeat = nil
        guard let old else { return }
        changed?(false, reason)
        Task { [relay, scope] in _ = try? await relay.call(scope, .release, epoch: old) }
    }

    @discardableResult
    func send(_ action: RelayAction, _ input: Record = [:], expected: String? = nil) async throws -> Record {
        guard let id = epoch, expected == nil || expected == id else { throw ServiceError("请先接管当前会话") }
        do {
            let result = try await relay.call(scope, action, input, epoch: id)
            guard id == epoch else { throw CancellationError() }
            return result
        } catch let err as ServiceError {
            if epoch == id && [401, 403, 409, 502, 503, 504].contains(err.status) { release(err.localizedDescription) }
            throw err
        }
    }

    func toggle(from page: UIViewController) {
        if active { TouchFeedback.play(.stop); release(); return }
        TouchFeedback.play(.tap)
        page.confirm("接管当前会话？", "接管后可以在这台设备上输入、停止或处理授权。电脑可以随时收回。", button: "接管") { [weak self, weak page] in
            page?.performTask { [weak page] in
                guard let self, !self.acquiring, !self.active else { return }
                try await self.take()
                if self.active, let page { TouchFeedback.play(.success, from: page) }
            }
        }
    }
}

final class HarnessPage: ListPage {
    private let api: API
    private var pairing: Task<Void, Never>?
    private var started: Date?
    init(_ api: API) {
        self.api = api
        super.init("Harness")
        source = { [weak self] in try await self?.loadRelay() ?? [] }
    }
    required init?(coder: NSCoder) { nil }
    deinit { pairing?.cancel() }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        if started != nil && pairing == nil { reload() }
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        pairing?.cancel()
        pairing = nil
    }

    private func loadRelay() async throws -> [Section] {
        pairing?.cancel()
        let name = UIDevice.current.userInterfaceIdiom == .pad ? "iPad · Coda Bot" : "iPhone · Coda Bot"
        let result: RelayPair
        do { result = try await api.typed(.harnessRelayPair, body: HarnessPairInput(name: name).fields()) }
        catch let error as ServiceError where error.status == 404 { throw ServiceError("电脑尚不支持可信接力，请更新电脑端") }
        if result.status == "pending" {
            if started == nil { started = Date() }
            guard let started, Date().timeIntervalSince(started) < 175 else {
                self.started = nil
                throw ServiceError("设备授权请求已过期")
            }
            pairing = Task { [weak self] in
                try? await Task.sleep(for: .seconds(3))
                if !Task.isCancelled && self?.viewIfLoaded?.window != nil { self?.reload() }
            }
            return [Section("请在电脑核对校验码", [Item(result.code ?? "", "设置 → 设备互联 → Harness 可信设备", symbol: "lock.shield")],
                            footer: "批准后，此设备可以查看和接管编程会话及远程终端。只需批准一次，可随时在电脑撤销。")]
        }
        started = nil
        guard result.status == "ready", let ticket = result.ticket?.nilIfEmpty else { throw ServiceError("请重新申请可信设备授权") }
        let relay = HarnessRelay(api: api, ticket: ticket)
        let projects = try await relay.call(.global, .projects).rows("projects")
        return [
            Section("远程", [Item("远程主机与终端", symbol: "terminal") { [weak self] in self?.push(HostPage(relay)) }]),
            Section("电脑上的工程", projects.map { project in
                Item(project.text("name", (project.text("directory") as NSString).lastPathComponent),
                     project.text("directory"), symbol: "folder") { [weak self] in self?.push(KernelPage(relay, project)) }
            }, footer: projects.isEmpty ? "请在电脑的 Harness 中打开工程。" : nil)
        ]
    }
}

private final class KernelPage: ListPage {
    let relay: HarnessRelay
    let project: Record
    private let names = ["coda": "Coda", "agy": "Antigravity", "dsh": "DeepSeek Harness", "codex": "Codex"]
    init(_ relay: HarnessRelay, _ project: Record) {
        self.relay = relay
        self.project = project
        super.init(project.text("name", "编程会话"))
        source = { [weak self] in
            guard let self else { return [] }
            let kernels = try await relay.call(.global, .kernels).rows("kernels")
            let entries = kernels.map { kernel -> Item in
                let vendor = kernel.text("vendor")
                let label = self.names[vendor] ?? vendor
                if !kernel.flag("available") { return Item(label, "电脑未检测到可用内核", symbol: "circle.dashed") }
                let detail = kernel.text("auth") == "authRequired" ? "请先在电脑登录" : ""
                return Item(label, detail, symbol: "bubble.left.and.text.bubble.right") { [weak self] in self?.sessions(vendor, title: label) }
            }
            return [
                Section("内核", entries),
                Section("版本控制", [Item("查看 Git 变更", symbol: "arrow.triangle.branch") { [weak self] in self?.changes() }])
            ]
        }
    }
    required init?(coder: NSCoder) { nil }

    private func sessions(_ vendor: String, title: String) {
        let scope = RelayScope(vendor: vendor, directory: project.text("directory"), sessionId: "")
        let page = ListPage(title, empty: "此工程还没有该内核的会话")
        let relay = relay
        let show: (Record) -> Void = { [weak page] row in
            var session = scope
            session.sessionId = row.text("sessionId", row.text("file"))
            let chat = CodingPage(relay, session, row.text("title", row.text("name", title)))
            page?.push(chat)
        }
        page.navigationItem.rightBarButtonItem = buttonItem("plus", "新建会话") { [weak page] in
            page?.performTask {
                let row = try await relay.call(scope, .create)
                page?.reload()
                show(row)
            }
        }
        page.source = {
            let history = try await relay.call(scope, .list).rows("sessions")
            return [Section("", history.filter { !$0.flag("archived") }.map { row in
                Item(row.text("title", row.text("name", "新对话")), row.text("updatedAt", row.text("modified")),
                     symbol: row.flag("running") ? "waveform" : "bubble.left") { show(row) }
            })]
        }
        push(page)
    }

    private func changes() {
        let scope = RelayScope(vendor: "coda", directory: project.text("directory"), sessionId: "")
        let page = ListPage("Git 变更", empty: "当前没有变更")
        page.source = { [weak page, relay] in
            let git = try await relay.call(scope, .gitStatus)
            if !git.flag("isRepo") { throw ServiceError("此目录未打开 Git 仓库") }
            return [Section(git.text("branch"), git.rows("entries").map { item in
                let title = item.text("path")
                let summary = item.flag("binary") ? "二进制文件" : "+\(item.number("added"))   −\(item.number("removed"))"
                return Item(title, summary, symbol: "doc") { [weak page] in
                    page?.performTask {
                        var query: Record = ["path": title]
                        query["oldPath"] = item.text("oldPath").nilIfEmpty
                        let response = try await relay.call(scope, .gitDiff, query)
                        let text = response.flag("binary") ? "二进制文件" : response.text("diff")
                        page?.push(TextPage(title, text: text + (response.flag("truncated") ? "\n差异已截断" : ""), code: true))
                    }
                }
            })]
        }
        push(page)
    }
}

private final class CodingPage: ConversationPage {
    let control: SessionControl
    private var connected = false
    private var limited = false
    private var values: [Record] = []
    private var waiting = false
    private var indicator: UIBarButtonItem!
    override var allowAppend: Bool { !waiting }
    override var hasInput: Bool { super.hasInput && !waiting }
    private var coda: Bool { control.scope.vendor == "coda" }

    init(_ relay: HarnessRelay, _ scope: RelayScope, _ title: String) {
        control = SessionControl(relay, scope)
        super.init(relay.api)
        self.title = title
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        indicator = UIBarButtonItem(title: "接管", primaryAction: UIAction { [weak self] _ in
            guard let self else { return }
            control.toggle(from: self)
        })
        navigationItem.rightBarButtonItem = indicator
        canWrite = false
        indicator.isEnabled = false
        control.changed = { [weak self] writable, reason in
            guard let self else { return }
            indicator.title = writable ? "交还" : "接管"
            navigationItem.prompt = reason
            canWrite = writable && connected && !limited
        }
        NotificationCenter.default.addObserver(self, selector: #selector(pause),
                                               name: UIApplication.didEnterBackgroundNotification, object: nil)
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
        indicator?.isEnabled = false
        control.release()
        super.stopWatching()
    }
    override func resume() { if viewIfLoaded?.window != nil { beginWatch() } }

    private func beginWatch() {
        liveTask?.cancel()
        let relay = control.relay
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
        control.release(reason)
        indicator.isEnabled = false
        navigationItem.prompt = "连接中断"
        canWrite = false
        busy = false
        setStatus(reason)
    }

    private func apply(_ view: Record) {
        guard view.text("sessionId") == control.scope.sessionId else { return }
        let initial = !connected
        connected = true
        limited = view.flag("readOnly")
        indicator.isEnabled = !limited
        if limited { control.release() }
        canWrite = control.active && !limited
        navigationItem.prompt = limited ? (view.flag("writerBusy") ? "其他进程正在写入 · 只读" : "仅电脑可操作") : control.active ? "此设备控制中" : "跟看中"
        title = view.text("title", title ?? "编程会话")
        busy = view.flag("running")
        lines = Line.history(view.rows("messages"))
        for card in view.rows("cards") where !lines.contains(where: { $0.id == card.text("callId") }) {
            lines.append(.prompt(card))
        }
        let cards = lines.compactMap(\.question)
        if !view.rows("permissions").isEmpty || !view.rows("questions").isEmpty || cards.contains(where: { questionRestriction($0) == nil }) {
            setStatus(control.active ? "等待处理请求…" : "接管后可处理请求", .asking)
        } else if let restricted = cards.first {
            showPending(restricted)
        } else if busy && lines.last?.role == "assistant" {
            setStatus("正在回复…", .writing)
        } else { setStatus(busy ? "正在执行…" : "", .running) }
        let models = view.rows("models")
        if coda {
            if modelId.isEmpty { modelId = view.text("modelId") }
            showModel(modelId)
        } else {
            values = models
            modelButton.isHidden = models.isEmpty
            let selected = models.first { $0.flag("selected") }
            showModel(selected?.text("id") ?? "", title: selected?.text("name").nilIfEmpty)
        }
        for p in view.rows("permissions") {
            let args = p.object("args")
            let description = args.keys.sorted().map { key in key + "  " + String(describing: args[key] ?? "") }.joined(separator: "\n")
            var q = p
            q["callId"] = p["requestId"]
            q["permission"] = true
            q["question"] = [p.text("toolName"), description].filter { !$0.isEmpty }.joined(separator: "\n")
            lines.append(.prompt(q))
        }
        for item in view.rows("questions") {
            var q = item
            q["callId"] = item["requestId"]
            lines.append(.prompt(q))
        }
        render(initial)
    }

    override var conversationContext: String { control.epoch ?? "" }
    override func modelActions() async throws -> [UIMenuElement] {
        if coda { return try await super.modelActions() }
        guard let epoch = control.epoch else { return [] }
        return values.map { model in
            let id = model.text("id")
            return UIAction(title: model.text("name", id), state: model.flag("selected") ? .on : .off) { [weak self] _ in
                guard let self, !busy, canWrite, control.epoch == epoch, !model.flag("selected") else { return }
                TouchFeedback.play(.selection)
                performTask { [control] in
                    try await control.send(.model, ["modelId": id], expected: epoch)
                    self.apply(try await control.relay.call(control.scope, .snapshot))
                }
            }
        }
    }

    override func submit() {
        guard canWrite, !waiting, !field.text.trimmed.isEmpty else { return }
        if coda && !busy && modelId.isEmpty { pickModel(); return }
        TouchFeedback.play(.press)
        let text = field.text ?? ""
        waiting = true
        updateActions()
        performTask { [self] in
            defer { waiting = false; updateActions() }
            try await control.send(.prompt, ["text": text, "modelId": modelId])
            if field.text == text { field.text = ""; textViewDidChange(field) }
            apply(try await control.relay.call(control.scope, .snapshot))
        }
    }

    override func stopTurn() {
        performTask { [control] in try await control.send(.cancel) }
    }

    override func askQuestion(_ q: Record, reply: @escaping (Record) -> Void) {
        guard !coda else { super.askQuestion(q, reply: reply); return }
        if q.flag("permission") {
            let choices = q.rows("options").filter {
                !$0.text("optionId").isEmpty && ["allow_once", "reject_once"].contains($0.text("kind"))
            }
            let alert = UIAlertController(title: q.text("title"), message: q.text("question"), preferredStyle: .alert)
            for choice in choices {
                let reject = choice.text("kind") == "reject_once"
                let name = choice.text("name", reject ? "拒绝" : "允许一次")
                alert.addAction(dialogAction(title: name, style: reject ? .destructive : .default) { _ in
                    reply(["optionId": choice.text("optionId")])
                })
            }
            if !choices.contains(where: { $0.text("kind") == "reject_once" }) {
                alert.addAction(dialogAction(title: "拒绝请求", style: .destructive) { _ in reply(["cancelled": true]) })
            }
            alert.addAction(dialogAction(title: "稍后", style: .cancel))
            present(alert, animated: true)
        } else {
            let props = q.object("schema").object("properties")
            let alert = UIAlertController(title: "回答问题", message: q.text("message"), preferredStyle: .alert)
            let keys = props.isEmpty ? ["answer"] : props.keys.sorted()
            for key in keys { alert.addTextField { $0.placeholder = (props[key] as? Record)?.text("title", key) ?? key } }
            alert.addAction(dialogAction(title: "回答", style: .default) { [weak alert] _ in
                let values = Dictionary(uniqueKeysWithValues: zip(keys, alert?.textFields?.map { $0.text ?? "" } ?? []))
                reply(["action": "accept", "content": values])
            })
            alert.addAction(dialogAction(title: "跳过", style: .destructive) { _ in reply(["action": "cancel"]) })
            alert.addAction(dialogAction(title: "稍后", style: .cancel))
            present(alert, animated: true)
        }
    }

    override func answer(_ q: Record, _ input: Record) async throws {
        guard let epoch = control.epoch else { throw CancellationError() }
        var response = input
        let key = coda ? "callId" : "requestId"
        response[key] = q[key]
        try await control.send(coda || q.flag("permission") ? .answer : .elicit, response, expected: epoch)
    }
}
