import UIKit
import SwiftTerm

final class HostPage: ListPage {
    let relay: HarnessRelay
    let scope = RelayScope(vendor: "terminal", directory: "", sessionId: "")
    private var connecting = false

    init(_ relay: HarnessRelay) {
        self.relay = relay
        super.init("远程主机", empty: "请先在电脑上添加主机")
        source = { [weak self] in
            guard let self else { return [] }
            let list = try await relay.call(scope, .hosts).rows("hosts")
            return [Section("由电脑连接", list.map { host in
                Item(host.text("alias"), host.text("status") == "connected" ? "已连接" : "未连接",
                     symbol: "server.rack") { [weak self] in self?.open(host) }
            })]
        }
    }
    required init?(coder: NSCoder) { nil }

    private func open(_ host: Record) {
        guard !connecting else { return }
        connecting = true
        navigationItem.prompt = "正在连接…"
        performTask { [self] in
            defer { connecting = false; navigationItem.prompt = nil }
            let input: Record = ["hostId": host.text("hostId")]
            _ = try await relay.call(scope, .connect, input)
            let page = ListPage(host.text("alias", "终端"))
            let relay = relay
            let showTerminal: (Record) -> Void = { [weak page] row in
                guard let id = row.text("terminalId").nilIfEmpty else { return }
                let target = RelayScope(vendor: "terminal", directory: "", sessionId: id)
                page?.push(TerminalPage(relay, target, title: row.text("title", host.text("alias"))))
            }
            var creating = false
            let start: (String, Bool, String?) -> Void = { [weak page] launch, persistent, attach in
                guard let page, !creating else { return }
                creating = true
                page.performTask {
                    defer { creating = false }
                    var request = input
                    request["launch"] = launch
                    request["persistence"] = persistent ? "tmux" : "plain"
                    request["cols"] = 80
                    request["rows"] = 26
                    request["attachSession"] = attach
                    let opened = try await relay.call(self.scope, .open, request)
                    page.reload()
                    showTerminal(opened)
                }
            }
            page.source = { [weak page] in
                let snapshot = try await relay.call(self.scope, .terminals, input)
                let active = snapshot.rows("terminals").filter { $0.text("status") != "ended" }
                let detached = snapshot.rows("sessions").filter { row in
                    !active.contains(where: { $0.text("sessionName") == row.text("name") })
                }
                let launchers = [("Shell", "shell"), ("Claude Code", "claudeCode"), ("Codex", "codex"), ("Antigravity", "agy")]
                return [
                    Section("运行中", active.map { row in
                        Item(row.text("title", "终端"), row.text("sessionName", row.text("launch")), symbol: "terminal") { showTerminal(row) }
                    }),
                    Section("可接续的 tmux 会话", detached.map { row in
                        Item(row.text("title", row.text("name")), row.text("command"), symbol: "arrow.triangle.2.circlepath") {
                            start("shell", true, row.text("name"))
                        }
                    }),
                    Section("可续接的远程对话", snapshot.rows("histories").map { row in
                        let label = launchers.first { $0.1 == row.text("adapter") }?.0 ?? "远程会话"
                        return Item(row.text("title", label), label, symbol: "clock.arrow.circlepath") { [weak page] in
                            guard let page, !creating else { return }
                            page.confirm("续接远程会话？", button: "续接") {
                                guard !creating else { return }
                                creating = true
                                page.performTask {
                                    defer { creating = false }
                                    var request = input
                                    request["historyId"] = row.text("id")
                                    let opened = try await relay.call(self.scope, .open, request)
                                    page.reload()
                                    showTerminal(opened)
                                }
                            }
                        }
                    }),
                    Section("新建终端", launchers.map { title, kind in
                        Item(title, symbol: "plus.circle") { [weak page] in
                            page?.choose("终端类型", rows: [Item("普通终端", id: "plain"), Item("持久终端", "tmux", id: "tmux")]) { value in
                                start(kind, value.first == "tmux", nil)
                            }
                        }
                    })
                ]
            }
            push(page)
            reload()
        }
    }
}

private final class Screen: TerminalView, HorizontalInput {
    var checkPaste: ((String) -> Void)?
    override func paste(_ sender: Any?) {
        if let text = UIPasteboard.general.string { checkPaste?(text) }
    }
}

final class TerminalPage: UIViewController, TerminalViewDelegate {
    let control: SessionControl
    fileprivate let screen = Screen(frame: CGRect(x: 0, y: 0, width: 360, height: 520), font: .monospacedSystemFont(ofSize: 12, weight: .regular))
    private var viewTask: Task<Void, Never>?
    private var writing: Task<Void, Never>?
    private var resizing: Task<Void, Never>?
    private var pending = Data()
    private var inputSeq = 0
    private var frameSeq: Int?
    private var dimensions: (Int, Int)?
    private var button: UIBarButtonItem!
    private var active = false

    init(_ relay: HarnessRelay, _ scope: RelayScope, title: String) {
        control = SessionControl(relay, scope)
        super.init(nibName: nil, bundle: nil)
        self.title = title
        hidesBottomBarWhenPushed = true
    }
    required init?(coder: NSCoder) { nil }
    deinit { viewTask?.cancel(); writing?.cancel(); resizing?.cancel() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        screen.nativeBackgroundColor = .black
        screen.nativeForegroundColor = .white
        screen.terminalDelegate = self
        screen.checkPaste = { [weak self] text in self?.paste(text) }
        screen.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(screen)
        let safe = view.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            screen.topAnchor.constraint(equalTo: safe.topAnchor), screen.leadingAnchor.constraint(equalTo: safe.leadingAnchor),
            screen.trailingAnchor.constraint(equalTo: safe.trailingAnchor), screen.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor)
        ])
        button = UIBarButtonItem(title: "接管", primaryAction: UIAction { [weak self] _ in
            guard let self else { return }
            control.toggle(from: self)
        })
        navigationItem.rightBarButtonItems = [
            button, buttonItem("text.book.closed", "会话记录") { [weak self] in self?.history() },
            buttonItem("keyboard.chevron.compact.down", "收起键盘") { [weak self] in _ = self?.screen.resignFirstResponder() }
        ]
        control.changed = { [weak self] active, reason in
            guard let self else { return }
            pending.removeAll()
            writing?.cancel()
            writing = nil
            resizing?.cancel()
            inputSeq = 0
            navigationItem.prompt = reason.nilIfEmpty ?? (active ? "此设备控制中" : "跟看中")
            button.title = active ? "交还" : "接管"
            if active {
                _ = screen.becomeFirstResponder()
                if let (cols, rows) = dimensions { sizeChanged(source: screen, newCols: cols, newRows: rows) }
            } else { _ = screen.resignFirstResponder() }
        }
        NotificationCenter.default.addObserver(self, selector: #selector(reconnect), name: UIApplication.willEnterForegroundNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(stop), name: UIApplication.didEnterBackgroundNotification, object: nil)
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        tabContainer?.setTerminalVisible(true)
        // 终端固定黑底，浅色模式下标题和状态也要用浅色字。
        navigationController?.navigationBar.overrideUserInterfaceStyle = .dark
    }
    private var tabContainer: RootTabs? {
        var next = parent
        while let page = next {
            if let root = page as? RootTabs { return root }
            next = page.parent
        }
        return nil
    }
    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        tabContainer?.setTerminalVisible(false)
        navigationController?.navigationBar.overrideUserInterfaceStyle = .unspecified
    }
    override func viewDidAppear(_ animated: Bool) { super.viewDidAppear(animated); active = true; reconnect() }
    override func viewDidDisappear(_ animated: Bool) { super.viewDidDisappear(animated); active = false; stop() }

    @objc private func stop() {
        viewTask?.cancel()
        viewTask = nil
        frameSeq = nil
        control.release()
    }
    @objc private func reconnect() {
        guard active else { return }
        stop()
        button.isEnabled = false
        navigationItem.prompt = "正在获取终端画面…"
        viewTask = Task { [weak self, control] in
            while self != nil && !Task.isCancelled {
                do {
                    try await control.relay.watch(control.scope) { [weak self] event in
                        guard let self else { throw CancellationError() }
                        let seq = event.number("seq")
                        let kind = event.text("type")
                        var data = Data()
                        if kind == "term.snapshot" || kind == "term.output" {
                            guard let encoded = event["data"] as? String, let bytes = Data(base64Encoded: encoded),
                                  event["seq"] is NSNumber, seq >= 0 else { throw ServiceError("无法解码终端画面") }
                            data = bytes
                        }
                        switch kind {
                        case "term.snapshot":
                            screen.resetToInitialState()
                            frameSeq = seq
                            navigationItem.prompt = control.active ? "此设备控制中" : "跟看中"
                            button.isEnabled = true
                        case "term.output":
                            // seq 是输出末尾的累计字节位置，终端块可能包含多字节文字和控制序列。
                            guard let latest = frameSeq else { throw ServiceError("正在等待终端快照") }
                            if seq <= latest { return }
                            guard seq - latest == data.count else { throw ServiceError("画面需要重新同步") }
                            frameSeq = seq
                        case "term.removed": throw ServiceError("此终端已关闭", status: 404)
                        case "state":
                            if event.text("status") == "ended" { throw ServiceError("此终端已结束", status: 404) }
                            return
                        default: return
                        }
                        if !data.isEmpty { screen.feed(byteArray: Array(data)[...]) }
                    }
                } catch is CancellationError { return }
                catch let error as ServiceError where [401,403,404,409].contains(error.status) {
                    self?.control.release()
                    self?.button.isEnabled = false
                    self?.navigationItem.prompt = error.localizedDescription
                    return
                } catch {
                    self?.navigationItem.prompt = error.localizedDescription
                }
                self?.control.release()
                self?.button.isEnabled = false
                self?.frameSeq = nil
                self?.navigationItem.prompt = "正在重连…"
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    private func history() {
        performTask { [self] in
            let result: Record
            do { result = try await control.relay.call(control.scope, .conversation) }
            catch let error as ServiceError where [400, 404, 409].contains(error.status) { result = [:] }
            let entries = result.rows("entries").compactMap { item -> String? in
                let text = item.text("text", item.text("name"))
                if text.isEmpty { return nil }
                let kind = ["user": "我", "text": "回复", "thinking": "思考", "toolUse": "工具", "toolResult": "结果"][item.text("kind")] ?? ""
                return kind + "\n" + text
            }
            if !entries.isEmpty { sheet(TextPage("会话记录", text: entries.joined(separator: "\n\n"))); return }
            let data = try await control.relay.call(control.scope, .history)
            guard let bytes = Data(base64Encoded: data.text("data")), !bytes.isEmpty else { throw ServiceError("此终端没有可读的历史记录") }
            sheet(TextPage("终端记录", text: String(decoding: bytes, as: UTF8.self), code: true))
        }
    }

    private func paste(_ text: String) {
        guard control.active, let epoch = control.epoch else { return }
        guard text.utf8.count < 256 * 1024 else { showError(ServiceError("请分段粘贴")); return }
        if text.contains(where: { $0.isNewline }) || text.unicodeScalars.contains(where: { $0.value < 32 }) {
            confirm("粘贴到远端终端？", String(text.prefix(1000)), button: "粘贴") { [weak self] in
                if self?.control.epoch == epoch { self?.screen.pasteText(text) }
            }
        } else { screen.pasteText(text) }
    }

    func sizeChanged(source: TerminalView, newCols: Int, newRows: Int) {
        guard (2...1000).contains(newCols), (2...500).contains(newRows) else { return }
        dimensions = (newCols, newRows)
        guard let id = control.epoch else { return }
        resizing?.cancel()
        resizing = performTask(feedbackOnError: false) { [control] in
            try await Task.sleep(for: .milliseconds(120))
            try await control.send(.resize, HarnessTerminalSize(cols: newCols, rows: newRows).fields(), expected: id)
        }
    }

    func send(source: TerminalView, data: ArraySlice<UInt8>) {
        guard let epoch = control.epoch, !data.isEmpty else { return }
        if pending.count + data.count > 512 * 1024 { control.release("输入积压，已暂停控制"); return }
        pending.append(contentsOf: data)
        guard writing == nil else { return }
        writing = Task { [weak self, control] in
            defer { if control.epoch == epoch { self?.writing = nil } }
            do {
                while !Task.isCancelled && control.epoch == epoch {
                    try await Task.sleep(for: .milliseconds(24))
                    guard let self, !pending.isEmpty else { return }
                    let packet = pending
                    pending.removeAll(keepingCapacity: true)
                    inputSeq += 1
                    let utf8 = String(data: packet, encoding: .utf8)
                    let value = utf8 ?? String(packet.map { Character(UnicodeScalar($0)) })
                    let input = HarnessTerminalInput(inputSeq: inputSeq, origin: "key", encoding: utf8 == nil ? "binary" : "utf8", data: value)
                    let ack = try await control.send(.input, input.fields(), expected: epoch)
                    guard ack.number("applied") == inputSeq else { throw ServiceError("终端输入序号不一致") }
                    if ack.flag("reclaimed") { navigationItem.prompt = "已从 Agent 收回，首个按键未转发" }
                    if pending.isEmpty { return }
                }
            } catch is CancellationError {
            } catch {
                if control.epoch == epoch { control.release("输入未确认，请重新接管") }
                self?.showError(error)
            }
        }
    }

    func setTerminalTitle(source: TerminalView, title: String) {}
    func hostCurrentDirectoryUpdate(source: TerminalView, directory: String?) {}
    func scrolled(source: TerminalView, position: Double) {}
    func clipboardCopy(source: TerminalView, content: Data) {}
    func clipboardRead(source: TerminalView) -> Data? { nil }
    func iTermContent(source: TerminalView, content: ArraySlice<UInt8>) {}
    func rangeChanged(source: TerminalView, startY: Int, endY: Int) {}
    func bell(source: TerminalView) {}
    func requestOpenLink(source: TerminalView, request: TerminalLinkRequest) {}
    func requestOpenLink(source: TerminalView, link: String, params: [String: String]) {}
}
