import UIKit

/// Coda 内核的权限模式（HD-D11）：电脑上的同一项设置，所有 Coda 会话共用。
enum CodaPermission {
    static let modes = ["auto", "ask", "full"]
    private static let labels = [
        "auto": ("自动", "日常操作直接做，消耗算力、删除、对外发送等有后果的操作才问你"),
        "ask": ("每次询问", "只有查看和整理 Coda 文件夹直接做，其他操作都先问你"),
        "full": ("完全访问", "通常直接执行；删除目标不确定时仍须确认，已知破坏性命令拒绝执行")
    ]
    static func label(_ mode: String) -> String { labels[mode]?.0 ?? mode }

    @MainActor
    static func load(_ relay: HarnessRelay, _ directory: String) async throws -> String {
        try await relay.call(RelayScope(vendor: "coda", directory: directory, sessionId: ""), .permission).text("mode")
    }

    @MainActor
    static func choices(_ current: String, _ relay: HarnessRelay, _ directory: String, from page: UIViewController,
                        done: @escaping (String) -> Void) -> [UIMenuElement] {
        let apply: (String) -> Void = { [weak page] mode in
            page?.performTask {
                let scope = RelayScope(vendor: "coda", directory: directory, sessionId: "")
                done(try await relay.call(scope, .setPermission, ["mode": mode]).text("mode", mode))
            }
        }
        return modes.map { mode in
            let action = touchAction(.selection, title: label(mode), attributes: mode == "full" && current != mode ? .destructive : [],
                                     state: mode == current ? .on : .off) { [weak page] _ in
                guard mode != current else { return }
                guard mode == "full" else { apply(mode); return }
                page?.confirm("开启完全访问？", "对电脑上所有 Coda 会话生效，通常不再询问。", button: "开启", destructive: true) { apply(mode) }
            }
            action.subtitle = labels[mode]?.1
            return action
        }
    }
}

/// 内核账号的额度窗口，读法与桌面额度面板一致。下拉时让电脑重新查询。
final class QuotaPage: ListPage {
    init(_ relay: HarnessRelay, _ scope: RelayScope, name: String) {
        super.init("账号额度", empty: "暂无额度信息")
        source = { [weak self] in
            let force = self?.refreshControl?.isRefreshing == true
            let data = try await relay.call(scope, .quota, ["force": force])
            var sections = data.rows("groups").map { group in
                Section(group.text("name") == data.text("tier") ? "" : Self.group(group.text("name"), name), group.rows("buckets").map { bucket in
                    let left = Self.remaining(bucket)
                    let symbol = left.map { $0 <= 5 ? "exclamationmark.triangle" : "gauge.with.dots.needle.33percent" } ?? "minus.circle"
                    let amount = bucket.flag("disabled") ? "未启用" : left.map { "剩余 " + Self.percent($0) } ?? ""
                    return Item(Self.bucket(bucket), [amount, Self.reset(bucket)].filter { !$0.isEmpty }.joined(separator: " · "), symbol: symbol)
                })
            }
            if sections.allSatisfy(\.items.isEmpty), let lines = data["rawLines"] as? [String], !lines.isEmpty {
                sections = [Section("", lines.map { Item($0, "") })]
            }
            let account = [name, data.text("tier")].filter { !$0.isEmpty }.joined(separator: " · ")
            return [Section("", [Item(account, data.text("notice", data.text("description")))])] + sections
        }
    }
    required init?(coder: NSCoder) { nil }

    private static func group(_ name: String, _ kernel: String) -> String {
        let key = name.trimmed.lowercased()
        return key == kernel.lowercased() ? "" : ["gemini models": "Gemini 模型", "claude and gpt models": "Claude 与 GPT 模型"][key] ?? name
    }

    private static func bucket(_ item: Record) -> String {
        let name = item.text("name").trimmed
        let known = ["five hour limit remaining": "5 小时窗口", "weekly limit remaining": "每周限额", "current session": "5 小时窗口",
                     "current week": "每周限额", "current week (all models)": "每周限额（全部模型）",
                     "current week (sonnet only)": "每周限额（Sonnet）", "current week (opus only)": "每周限额（Opus）", "extra usage": "额外用量"]
        // Claude Code 会在名称后附上「 · 2x」这类说明。
        let parts = name.components(separatedBy: " · ")
        let suffix = parts.dropFirst().map { " · " + $0 }.joined()
        let base = parts[0].lowercased()
        if let label = known[base] { return label + suffix }
        if base.hasPrefix("current week ("), base.hasSuffix(")") { return "每周限额（" + parts[0].dropFirst(14).dropLast() + "）" + suffix }
        if name.contains(where: { $0.isLetter || $0.isNumber }) { return name }
        return ["5h": "5 小时窗口", "weekly": "每周限额", "extra": "额外用量"][item.text("window")] ?? "额度窗口"
    }

    private static func remaining(_ item: Record) -> Double? {
        if item.flag("disabled") { return nil }
        if let left = (item["remainingFraction"] as? NSNumber)?.doubleValue { return min(1, max(0, left)) * 100 }
        if let used = (item["usedPercent"] as? NSNumber)?.doubleValue { return min(100, max(0, 100 - used)) }
        return nil
    }

    private static func percent(_ value: Double) -> String {
        if value > 0, value < 1 { return "<1%" }
        if value > 99, value < 100 { return ">99%" }
        return "\(Int(value.rounded()))%"
    }

    /// 终端里读到的「Resets Dec 30, 9am (Europe/Paris)」换成时间，手机与远程主机可能不在同一时区。
    private static func spoken(_ text: String) -> Date? {
        guard text.lowercased().hasPrefix("resets "), let open = text.lastIndex(of: "("), text.hasSuffix(")"),
              let zone = TimeZone(identifier: String(text[text.index(after: open)...].dropLast())) else { return nil }
        let value = String(text[..<open].dropFirst(7)).trimmed
        let parser = DateFormatter()
        parser.locale = Locale(identifier: "en_US_POSIX")
        parser.timeZone = zone
        parser.amSymbol = "am"
        parser.pmSymbol = "pm"
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = zone
        for (format, daily) in [("h:mma", true), ("ha", true), ("MMM d, h:mma", false), ("MMM d, ha", false)] {
            parser.dateFormat = format
            guard let found = parser.date(from: value) else { continue }
            let parts = calendar.dateComponents(daily ? [.hour, .minute] : [.month, .day, .hour, .minute], from: found)
            return calendar.nextDate(after: Date(), matching: parts, matchingPolicy: .nextTime)
        }
        return nil
    }

    private static func reset(_ item: Record) -> String {
        let format = ISO8601DateFormatter()
        var date = format.date(from: item.text("resetTime"))
        if date == nil {
            format.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
            date = format.date(from: item.text("resetTime"))
        }
        guard let date = date ?? spoken(item.text("resetText")) else { return item.text("resetText") }
        if date <= Date() { return "重置时间已过，请刷新" }
        return RelativeDateTimeFormatter().localizedString(for: date, relativeTo: Date()) + "重置"
    }
}

/// 远程子代理自己的会话记录，只读。
final class SubagentPage: ConversationPage {
    override var compactSteps: Bool { true }
    private let relay: HarnessRelay
    private let scope: RelayScope
    private let agent: String

    init(_ relay: HarnessRelay, _ scope: RelayScope, agent: String, title: String, avatar: String) {
        self.relay = relay
        self.scope = scope
        self.agent = agent
        super.init(relay.api)
        self.title = title
        self.avatar = avatar
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        canWrite = false
        surface.isHidden = true
        navigationItem.rightBarButtonItem = buttonItem("arrow.clockwise", "刷新") { [weak self] in self?.load() }
        setStatus("正在读取…", .running)
        load()
    }

    private func load() {
        performTask { [weak self] in
            guard let self else { return }
            defer { setStatus("") }
            let data = try await relay.call(scope, .subagent, ["agentId": agent])
            let first = lines.isEmpty
            lines = Line.history(data.rows("messages"))
            if data.flag("truncated") { lines.insert(Line("较早的内容未列出", role: "error", name: "只显示最近的记录", id: "truncated"), at: 0) }
            render(first)
        }
    }

    override func toolDetail(_ id: String) async throws -> Record {
        try await relay.call(scope, .detail, ["id": id, "agentId": agent])
    }
    override func openFile(_ file: Record) { showError(ServiceError("远程主机上的文件请在终端里查看")) }
}
