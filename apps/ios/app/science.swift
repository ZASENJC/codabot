import UIKit
import PDFKit

final class SciencePage: ListPage {
    let api: API
    private var opening = false
    init(_ api: API) {
        self.api = api
        super.init("Science", empty: "请先在电脑上打开论文工程")
        source = { [weak self] in
            let projects = try await api.json(.scienceProjects).rows("items")
            return [Section("论文工程", projects.map { project in
                let summary = "\(project.number("literatureCount")) 篇文献 · \(project.number("knowledgeCount")) 张知识卡"
                return Item(project.text("title", project.text("name")), project.flag("missing") ? "目录已失效" : summary, symbol: "books.vertical") { [weak self] in
                    self?.open(project)
                }
            })]
        }
    }
    required init?(coder: NSCoder) { nil }

    private func open(_ project: Record, force: Bool = false) {
        guard !opening, !project.flag("missing") else { return }
        opening = true
        performTask { [self] in
            defer { opening = false }
            let lease = try ProjectLease(api: api, directory: project.text("directory"))
            do { try await lease.claim(force: force) }
            catch let e as ServiceError where e.status == 409 && !force {
                confirm("接管论文工程？", "\(e.message)。另一端将失去编辑权，请先确认其工作已保存。", button: "接管") { [weak self] in
                    self?.open(project, force: true)
                }
                return
            }
            _ = try await lease.api.json(.scienceProjectsOpen, ["directory": lease.directory])
            push(PaperProject(lease, title: project.text("title", project.text("name"))))
        }
    }
}

@MainActor
private final class ProjectLease {
    let api: API
    let directory: String
    private let input: Record
    private var heartbeat: Task<Void, Never>?
    private var held = false
    private var lastSuccess = ContinuousClock.now
    var lost: ((Error) -> Void)?

    init(api: API, directory: String) throws {
        let id = UUID().uuidString.lowercased()
        self.api = try api.scoped(id)
        self.directory = directory
        self.input = try ClientLease(directory: directory, clientId: id).fields()
    }

    func claim(force: Bool) async throws {
        var body = input
        body["force"] = force
        _ = try await api.json(.workspacesLeaseClaim, body)
        held = true
        lastSuccess = .now
        heartbeat = Task { [weak self, api, input] in
            while !Task.isCancelled {
                do {
                    try await Task.sleep(for: .seconds(30))
                    _ = try await api.json(.workspacesLeaseHeartbeat, input)
                    self?.lastSuccess = .now
                } catch is CancellationError { return }
                catch {
                    guard let self else { return }
                    if (error as? ServiceError)?.status == 409 || lastSuccess.duration(to: .now) >= .seconds(90) {
                        held = false
                        lost?(error)
                        return
                    }
                }
            }
        }
    }

    func require() throws {
        guard held, lastSuccess.duration(to: .now) < .seconds(90) else {
            throw ServiceError("工程占用已失效，请重新打开")
        }
    }

    deinit {
        heartbeat?.cancel()
        if held {
            Task { [api, input] in _ = try? await api.json(.workspacesLeaseRelease, input) }
        }
    }
}

private final class PaperProject: ListPage {
    let lease: ProjectLease
    var papers: [Record] = []
    var pinned: Set<String> = []
    var query: [String: String] { ["directory": lease.directory] }

    init(_ lease: ProjectLease, title: String) {
        self.lease = lease
        super.init(title)
        lease.lost = { [weak self] error in
            guard let self else { return }
            let nav = navigationController
            nav?.popToRootViewController(animated: true)
            nav?.topViewController?.showError(error, feedback: false)
        }
        source = { [weak self] in
            guard let self else { return [] }
            let tree = try await lease.api.json(.scienceWorkspaceTree, query: query)
            let sessions = try await lease.api.json(.scienceSessions, query: query).rows("items")
            papers = tree.rows("literature")
            let actions = [
                Item("新建问答", symbol: "bubble.left.and.text.bubble.right") { [weak self] in self?.create(round: false) },
                Item("发起圆桌", "选择 2 至 4 个不同模型", symbol: "person.3") { [weak self] in self?.create(round: true) },
                Item("引用文献", "已选 \(pinned.count) 篇", symbol: "pin") { [weak self] in self?.references() }
            ]
            return [
                Section("讨论", actions),
                Section("历史讨论", sessions.filter { !$0.flag("archived") }.map { session in
                    Item(session.text("title", "讨论"), symbol: session.text("mode") == "roundtable" ? "person.3" : "bubble.left") { [weak self] in self?.showChat(session) }
                }),
                Section("文献", papers.map { paper in
                    let authors = (paper["authors"] as? [String] ?? []).joined(separator: "、")
                    return Item(paper.text("title"), authors, symbol: paper.flag("hasPdf") ? "doc.richtext" : "text.document") { [weak self] in self?.read(paper) }
                }),
                Section("知识卡", tree.rows("knowledge").map { card in
                    Item(card.text("title"), symbol: "rectangle.stack") { [weak self] in self?.knowledge(card) }
                })
            ]
        }
    }
    required init?(coder: NSCoder) { nil }

    private func references() {
        guard !papers.isEmpty else { showError(ServiceError("此工程没有可引用的文献")); return }
        choose("引用文献", rows: papers.map { Item($0.text("title"), id: $0.text("slug")) },
               multiple: true, selected: Array(pinned)) { [weak self] values in
            self?.pinned = Set(values)
            self?.reload()
        }
    }

    private func create(round: Bool) {
        performTask { [self] in
            try lease.require()
            let session = try await lease.api.json(.scienceSessionsCreate, [
                "directory": lease.directory, "mode": round ? "roundtable" : "single"
            ])
            showChat(session)
            reload()
        }
    }

    private func showChat(_ session: Record) {
        let refs: [Record] = papers.filter { pinned.contains($0.text("slug")) }.map {
            ["kind": "paper", "id": $0.text("slug"), "slug": $0.text("slug"), "title": $0.text("title")]
        }
        let page = DiscussionPage(lease, session: session, refs: refs)
        page.changed = { [weak self] in self?.reload() }
        push(page)
    }

    private func read(_ paper: Record) {
        performTask { [self] in
            var input = query
            input["slug"] = paper.text("slug")
            let result = try await lease.api.json(.scienceLiteraturePaper, query: input)
            let page = TextPage(paper.text("title"), text: result.text("fulltext", paper.text("abstractText")))
            if result.flag("hasPdf") {
                page.navigationItem.rightBarButtonItem = buttonItem("doc.richtext", "阅读 PDF") { [weak page, api = lease.api, input] in
                    page?.performTask {
                        let bytes = try await api.data(.scienceLiteraturePdf, query: input)
                        guard let document = PDFDocument(data: bytes) else { throw ServiceError("无法读取 PDF 文件") }
                        let viewer = UIViewController()
                        viewer.title = paper.text("title")
                        let pdf = PDFView()
                        pdf.autoScales = true
                        pdf.document = document
                        viewer.view = pdf
                        page?.push(viewer)
                    }
                }
            }
            push(page)
        }
    }

    private func knowledge(_ card: Record) {
        performTask { [self] in
            var input = query
            input["path"] = card.text("path")
            let body = try await lease.api.json(.scienceKnowledgeRead, query: input)
            push(TextPage(card.text("title"), text: body.text("content")))
        }
    }
}

private final class DiscussionPage: ConversationPage {
    let lease: ProjectLease
    let session: Record
    var refs: [Record]
    var round: Bool { session.text("mode") == "roundtable" }
    var input: [String: String] { ["directory": lease.directory, "sessionId": session.text("sessionId")] }
    var seats: [Record] = []
    var moderator: Record = [:]
    var lastRound: Record = [:]
    var entry = ""
    var saving = ""
    var roundId = ""
    var changed: (() -> Void)?
    override var allowAppend: Bool { round && !roundId.isEmpty }

    init(_ lease: ProjectLease, session: Record, refs: [Record]) {
        self.lease = lease
        self.session = session
        self.refs = refs
        super.init(lease.api)
        title = session.text("title", round ? "圆桌" : "问答")
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        navigationItem.rightBarButtonItem = buttonItem("square.and.arrow.down", "保存知识卡") { [weak self] in self?.saveCard() }
        if !refs.isEmpty { navigationItem.prompt = "已引用 \(refs.count) 篇文献" }
        if round {
            showModel("", title: "选择席位", symbol: "person.3.fill")
            _ = addTool("at", "追问席位") { [weak self] in TouchFeedback.play(.tap); self?.follow() }
        }
        canWrite = false
        performTask { [self] in try await loadHistory(); canWrite = true }
    }

    private func loadHistory() async throws {
        let data = try await api.json(.scienceSessionsHistory, query: input)
        var view: [Line] = []
        for message in data.rows("messages") {
            let previous = message.object("roundtable")
            if !previous.isEmpty {
                lastRound = previous
                roundId = previous.text("roundId")
                let participants = previous.rows("seats")
                var summary: [String] = []
                for seat in participants {
                    let text = seat.text("content", seat.text("error"))
                    view.append(Line(text, name: seat.text("roleName"), note: seat.text("modelLabel", seat.text("modelId"))))
                    if !seat.text("reviewContent").isEmpty { view.append(Line(seat.text("reviewContent"), name: "交叉评议")) }
                    if !text.isEmpty { summary.append(seat.text("roleName") + "\n" + text) }
                }
                let conclusion = previous.object("moderator").text("content")
                if !conclusion.isEmpty { view.append(Line(conclusion, name: "综合结论")) }
                for follow in previous.rows("followUps") {
                    view.append(Line(follow.text("prompt"), role: "user"))
                    view.append(Line(follow.text("content", follow.text("error")), name: follow.text("targetSeatName")))
                }
                entry = message.text("entryId", previous.text("entryId", message.text("id")))
                saving = conclusion.nilIfEmpty ?? summary.joined(separator: "\n\n")
            } else {
                view += Line.history([message])
                if message.text("role") == "assistant", !message.flag("cancelled"), message.text("error").isEmpty {
                    entry = message.text("entryId", message.text("id"))
                    saving = message.text("content")
                }
            }
        }
        lines = view
        render(true)
    }

    override func modelActions() async throws -> [UIMenuElement] {
        guard round else { return try await super.modelActions() }
        catalog = try await api.models()
        guard catalog.count >= 2 else { throw ServiceError("圆桌需要两个不同的账号模型") }
        let choices = catalog.map { Item($0.label, $0.providerLabel, id: $0.modelId) }
        let available = Set(catalog.map(\.modelId))
        let selected = seats.map { $0.text("modelId") }.filter { available.contains($0) }
        return ModelMenu.multiple(choices, selected: selected, title: "选择 2 至 4 个席位，首个模型兼任综合") { [weak self] ids in
            guard let self, canWrite, !busy else { return }
            guard (2...4).contains(ids.count) else { showError(ServiceError("请选择 2 至 4 个不同模型")); return }
            let roles = ["方法论", "反方审阅", "实证分析", "跨学科视角"]
            do {
                seats = try ids.enumerated().map { index, id in
                    try ScienceSeat(seatId: "seat\(index + 1)", roleName: roles[index], modelId: id).fields()
                }
            } catch { showError(error); return }
            moderator = ["modelId": ids[0]]
            showModel("", title: "\(ids.count) 个席位", symbol: "person.3.fill")
        }
    }

    override func submit() {
        let text = field.text.trimmed
        guard !text.isEmpty else { return }
        if busy && round { steer(text, target: nil); return }
        if (round && seats.isEmpty) || (!round && modelId.isEmpty) { pickModel(); return }
        var body: Record = input
        body["prompt"] = text
        body["pinnedRefs"] = refs
        if round {
            body["seats"] = seats
            body["moderator"] = moderator
            confirm("开始圆桌？", "本轮有 \(seats.count) 个模型参与发言、互评和综合，将产生多次模型调用。", button: "开始") { [weak self] in
                self?.roundId = ""
                self?.run(.scienceRoundtableStart, body)
            }
        } else {
            body["modelId"] = modelId
            run(.scienceChatStream, body)
        }
    }

    private func run(_ op: Endpoint, _ body: Record) {
        guard !busy else { return }
        do { try lease.require() } catch { showError(error); return }
        TouchFeedback.play(.press)
        busy = true
        setStatus("正在讨论…")
        field.text = ""
        textViewDidChange(field)
        lines.append(Line(body.text("prompt"), role: "user"))
        render(true)
        let turn = UUID().uuidString
        liveTask = Task { [weak self, api] in
            var done = false
            defer { self?.busy = false; self?.setStatus("") }
            do {
                try await api.stream(op, body) { [weak self] e in
                    guard let self else { throw CancellationError() }
                    let type = e.text("type")
                    switch type {
                    case "approval":
                        let approval = e.object("approval")
                        var q = approval.object("request")
                        q["callId"] = approval.text("toolCallId")
                        lines.append(.prompt(q))
                        render()
                    case "roundStarted": roundId = e.text("roundId"); updateActions()
                    case "stageChanged": setStatus(["blind":"独立发言", "review":"交叉评议", "revise":"修订", "synthesis":"综合结论"][e.text("stage")] ?? "正在讨论…")
                    case "seatText", "moderatorText", "followUpText":
                        let seat = e.text("seatId")
                        let key = turn + seat + type + e.text("stage") + String(e.number("iteration"))
                        if !lines.contains(where: { $0.id == key }) {
                            let name = seats.first { $0.text("seatId") == seat }?.text("roleName") ?? (type == "moderatorText" ? "综合结论" : "追问")
                            lines.append(Line("", name: name, id: key))
                        }
                        var delta = e
                        delta["type"] = "text"
                        delta["blockId"] = key
                        increment(delta)
                    case "done": done = true
                    case "error": throw ServiceError(e.text("message", "讨论失败"))
                    default: increment(e)
                    }
                }
                guard done else { throw ServiceError("连接中断，请先查看历史讨论") }
                try await self?.loadHistory()
                self?.changed?()
            } catch is CancellationError {
            } catch {
                self?.showError(error)
                if self?.field.text.isEmpty == true { self?.field.text = body.text("prompt") }
            }
        }
    }
    override func stopTurn() {
        performTask { [self] in
            _ = try await api.json(round ? .scienceRoundtableStop : .scienceChatStop, input)
        }
    }

    override func answer(_ question: Record, _ answer: Record) async throws {
        try lease.require()
        var body: Record = input
        body["toolCallId"] = question.text("callId")
        if answer.flag("cancelled") { body["skipped"] = true }
        else { body.merge(answer) { _, new in new } }
        _ = try await api.json(.scienceChatAnswer, body)
    }

    private func follow() {
        let candidates = busy ? seats : lastRound.rows("seats")
        guard !roundId.isEmpty, !candidates.isEmpty, !field.text.trimmed.isEmpty else {
            showError(ServiceError("请先输入要向本轮席位提出的问题")); return
        }
        choose("选择席位", rows: candidates.map { Item($0.text("roleName"), id: $0.text("seatId")) }) { [weak self] ids in
            guard let self, let target = candidates.first(where: { $0.text("seatId") == ids.first }) else { return }
            if busy { steer(field.text.trimmed, target: target); return }
            var body: Record = input
            body["roundId"] = roundId
            body["targetSeatId"] = target["seatId"]
            body["targetSeatName"] = target["roleName"]
            body["prompt"] = field.text.trimmed
            body["pinnedRefs"] = refs
            run(.scienceRoundtableFollowUp, body)
        }
    }

    private func steer(_ text: String, target: Record?) {
        performTask { [self] in
            try lease.require()
            var body: Record = input
            body["roundId"] = roundId
            body["content"] = text
            body["targetSeatId"] = target?["seatId"]
            body["targetSeatName"] = target?["roleName"]
            let reply = try await api.json(.scienceRoundtableSteer, body)
            guard reply.flag("accepted") else { throw ServiceError("当前阶段无法插话，请在本轮结束后追问") }
            TouchFeedback.play(.press, from: self)
            if field.text.trimmed == text { field.text = ""; textViewDidChange(field) }
            lines.append(Line(text, role: "user"))
            render(true)
        }
    }

    private func saveCard() {
        guard !entry.isEmpty, !saving.isEmpty, !busy else { showError(ServiceError("请先完成讨论")); return }
        ask("保存知识卡", value: session.text("title"), button: "保存") { [weak self] title in
            guard let self else { return }
            performTask { [self] in
                try self.lease.require()
                var payload: Record = self.input
                payload["entryId"] = self.entry
                payload["title"] = title
                payload["content"] = self.saving
                payload["paperSlugs"] = self.refs.map { $0.text("slug") }
                if self.round { payload["seats"] = self.lastRound.rows("seats").map { $0.filter { ["seatId", "roleName", "modelId", "thinkingLevel"].contains($0.key) } } }
                _ = try await self.api.json(.scienceKnowledgeSaveCard, payload)
                TouchFeedback.play(.success, from: self)
                self.setStatus("已存入知识卡")
                self.changed?()
            }
        }
    }
}
