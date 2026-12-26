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

/// 接力凭据只存在电脑内存里，电脑重启或闲置一阵就作废；设备仍获批准时重新领取即可，各页面共用同一份。
@MainActor
final class RelayTicket {
    private(set) var value: String
    /// 设备已不在获批名单里：不再自动申请，由用户回到首页重新发起。
    private var revoked = false
    private var renewing: Task<Bool, Error>?
    init(_ value: String) { self.value = value }

    static func pair(_ api: API) async throws -> RelayPair {
        let name = UIDevice.current.userInterfaceIdiom == .pad ? "iPad · Coda Bot" : "iPhone · Coda Bot"
        return try await api.typed(.harnessRelayPair, body: HarnessPairInput(name: name).fields())
    }

    /// `used` 是刚被拒绝的凭据。返回是否换到了新的，凭据没变说明拒绝另有原因。
    func renew(_ api: API, used: String) async throws -> Bool {
        if value != used { return true }
        if revoked { return false }
        if let renewing { return try await renewing.value }
        let request = Task { [weak self] () async throws -> Bool in
            defer { self?.renewing = nil }
            let result = try await Self.pair(api)
            guard let self else { return false }
            guard let next = result.ticket?.nilIfEmpty else { revoked = true; return false }
            value = next
            return next != used
        }
        renewing = request
        return try await request.value
    }
}

@MainActor
struct HarnessRelay {
    let api: API
    let pass: RelayTicket
    var ticket: String { pass.value }
    init(api: API, ticket: String) {
        self.api = api
        pass = RelayTicket(ticket)
    }

    func call(_ scope: RelayScope, _ action: RelayAction, _ input: Record = [:], epoch: String? = nil) async throws -> Record {
        try await renewing { try await api.json(.harnessRelayCommand, scope.envelope($0, action, input, epoch)) }
    }
    func watch(_ scope: RelayScope, event: @escaping (Record) throws -> Void) async throws {
        try await renewing { try await api.stream(.harnessRelayEvents, scope.envelope($0, .events), event: event) }
    }

    /// 凭据失效时电脑在执行前就拒绝，换新后重试一次不会重复操作。
    private func renewing<T>(_ run: (String) async throws -> T) async throws -> T {
        let used = pass.value
        do { return try await run(used) } catch let error as ServiceError where error.status == 403 {
            guard (try? await pass.renew(api, used: used)) == true else { throw error }
            return try await run(pass.value)
        }
    }
}

/// 工程会话的内核（HD-D4）：本机四个内核，以及在远程主机终端里运行的 TUI（HD2）。
enum HarnessKernel: String, CaseIterable {
    case coda, agy, dsh, codex, claudeCode, tuiCodex, tuiAgy

    static let local: [HarnessKernel] = [.coda, .agy, .dsh, .codex]
    static let remote: [HarnessKernel] = [.claudeCode, .tuiCodex, .tuiAgy]
    var isRemote: Bool { Self.remote.contains(self) }
    /// 接力请求里的 `vendor`：远程 TUI 统一为 `tui`。
    var vendor: String { isRemote ? "tui" : rawValue }
    /// 远程 TUI 的 CLI 适配器名。
    var adapter: String {
        switch self {
        case .claudeCode: "claudeCode"
        case .tuiCodex: "codex"
        case .tuiAgy: "agy"
        default: rawValue
        }
    }

    var name: String {
        switch self {
        case .coda: "Coda"
        case .agy, .tuiAgy: "Antigravity"
        case .dsh: "DeepSeek Harness"
        case .codex, .tuiCodex: "Codex"
        case .claudeCode: "Claude Code"
        }
    }

    var logoName: String {
        switch self {
        case .coda: "moduleBot"
        case .agy, .tuiAgy: "modelAntigravity"
        case .dsh: "modelDeepseek"
        case .codex, .tuiCodex: "kernelCodex"
        case .claudeCode: "kernelClaudeCode"
        }
    }

    var shortName: String { self == .dsh ? "DeepSeek" : name }
}

/// 把矢量品牌图缩到按钮里用的尺寸，保留模板着色。
func fittedImage(_ image: UIImage?, _ side: CGFloat) -> UIImage? {
    guard let image, image.size.width > 0, image.size.height > 0 else { return image }
    let scale = min(side / image.size.width, side / image.size.height)
    let size = CGSize(width: image.size.width * scale, height: image.size.height * scale)
    return UIGraphicsImageRenderer(size: size).image { _ in image.draw(in: CGRect(origin: .zero, size: size)) }
        .withRenderingMode(image.renderingMode)
}

/// 对话页标题：会话名在上，「内核 · 模型 · 强度」在下，点按弹出会话设置。
@MainActor
func applyHeading(_ button: UIButton, title: String, subtitle: String) {
    var config = UIButton.Configuration.plain()
    config.title = title
    config.subtitle = subtitle
    config.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { input in
        var output = input
        output.font = UIFontMetrics(forTextStyle: .headline).scaledFont(for: .systemFont(ofSize: 16, weight: .semibold), maximumPointSize: 18)
        return output
    }
    config.subtitleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { input in
        var output = input
        output.font = UIFontMetrics(forTextStyle: .caption1).scaledFont(for: .systemFont(ofSize: 12), maximumPointSize: 13)
        output.foregroundColor = .secondaryLabel
        return output
    }
    config.baseForegroundColor = .label
    config.titleAlignment = .leading
    config.titleLineBreakMode = .byTruncatingTail
    config.subtitleLineBreakMode = .byTruncatingTail
    config.contentInsets = headingInsets
    button.configuration = config
    button.accessibilityLabel = title
    button.accessibilityValue = subtitle
    button.accessibilityHint = "模型、思考强度与权限"
    button.invalidateIntrinsicContentSize()
}

/// 标题按钮的宽度与菜单：菜单内容在点开时按当前状态生成。
@MainActor
func prepareHeading(_ button: HeadingButton, in page: UIViewController, load: @escaping @MainActor () async throws -> [UIMenuElement]) {
    button.enableTouchMenu()
    button.menu = UIMenu(children: [ModelMenu.deferred(load)])
    placeHeading(button, in: page, width: 280)
}

/// 导航栏按按钮自身的内容宽度排版，外加的宽度约束不起作用，所以由按钮自己封顶。
final class HeadingButton: UIButton {
    var limit: CGFloat = 190 { didSet { if limit != oldValue { invalidateIntrinsicContentSize() } } }
    override var intrinsicContentSize: CGSize { cap(super.intrinsicContentSize) }
    override func sizeThatFits(_ size: CGSize) -> CGSize { cap(super.sizeThatFits(size)) }
    override func systemLayoutSizeFitting(_ target: CGSize, withHorizontalFittingPriority horizontal: UILayoutPriority,
                                          verticalFittingPriority vertical: UILayoutPriority) -> CGSize {
        cap(super.systemLayoutSizeFitting(target, withHorizontalFittingPriority: horizontal, verticalFittingPriority: vertical))
    }
    private func cap(_ size: CGSize) -> CGSize { CGSize(width: min(size.width, limit), height: size.height) }
}

/// 标题只用右侧按钮剩下的宽度：放不下时系统会把标题整个收走。`icons` 是图标按钮个数，`handBack` 表示还有「交还」。
@MainActor
func headingLimit(in page: UIViewController, icons: Int, handBack: Bool) -> CGFloat {
    let taken = 144 + CGFloat(icons) * 48 + (handBack ? 76 : 0)
    return min(280, max(80, page.view.bounds.width - taken))
}

/// 导航栏会把自定义视图按胶囊形裁边，文字要离开两端。
let headingInsets = NSDirectionalEdgeInsets(top: 0, leading: 12, bottom: 0, trailing: 12)

/// 标题左对齐，紧跟返回或侧栏按钮，宽度随文字、不超过上限。
@MainActor
@discardableResult
func placeHeading(_ button: UIButton, in page: UIViewController, width: CGFloat) -> NSLayoutConstraint {
    let limit = button.widthAnchor.constraint(lessThanOrEqualToConstant: width)
    limit.isActive = true
    button.contentHorizontalAlignment = .leading
    button.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
    let item = UIBarButtonItem(customView: button)
    item.hidesSharedBackground = true
    page.navigationItem.leftItemsSupplementBackButton = true
    page.navigationItem.leftBarButtonItems = (page.navigationItem.leftBarButtonItems ?? []) + [item]
    // 页面仍有 title 供返回菜单使用，不在中间重复显示。
    page.navigationItem.titleView = UIView()
    return limit
}

/// 外部内核的权限相关设置：模式、内核另给的选项，以及 agy 的终端沙盒与完全访问（HD-D11）。
@MainActor
func kernelSettingsMenu(_ kernel: HarnessKernel, options: [AcpOption], settings: Record, from page: UIViewController,
                        configure: @escaping (Record) -> Void) -> [UIMenuElement] {
    let choose: (String, String) -> Void = { [weak page] id, value in
        let input: Record = ["configId": id, "value": value]
        guard value == AcpOption.fullAccess else { configure(input); return }
        page?.confirm("开启完全访问？", "越界写文件与运行命令都不再询问，只作用于当前会话。", button: "开启", destructive: true) { configure(input) }
    }
    var rows: [UIMenuElement] = []
    if let mode = options.first(where: \.isMode) {
        rows.append(UIMenu(title: mode.name.nilIfEmpty ?? "模式", subtitle: mode.currentName.nilIfEmpty, image: icon("checkmark.shield"),
                           options: .singleSelection, children: mode.menu(choose: choose)))
    }
    for extra in options where !extra.isModel && !extra.isEffort && !extra.isMode {
        rows.append(UIMenu(title: extra.name, subtitle: extra.currentName.nilIfEmpty, image: icon("slider.horizontal.3"),
                           options: .singleSelection, children: extra.menu(choose: choose)))
    }
    if kernel == .agy, settings["sandbox"] != nil {
        let sandbox = settings.flag("sandbox"), full = settings.flag("fullAccess")
        rows.append(UIMenu(options: .displayInline, children: [
            touchAction(.selection, title: "终端沙盒", image: icon("shippingbox"), state: sandbox ? .on : .off) { [weak page] _ in
                page?.confirm(sandbox ? "关闭终端沙盒？" : "开启终端沙盒？", "切换会重启 agy，进行中的回复会中断。", button: sandbox ? "关闭" : "开启") {
                    configure(["settings": ["sandbox": !sandbox]])
                }
            },
            touchAction(.selection, title: "完全访问", image: icon("exclamationmark.shield"),
                        attributes: full ? [] : .destructive, state: full ? .on : .off) { [weak page] _ in
                if full { configure(["settings": ["fullAccess": false]]); return }
                page?.confirm("开启完全访问？", "对所有 agy 会话生效，不再逐项请求授权。切换会重启 agy，进行中的回复会中断。", button: "开启", destructive: true) {
                    configure(["settings": ["fullAccess": true]])
                }
            }
        ]))
    }
    return rows
}

/// 新建窗口里的内核选项：图标、名称与不可用原因。
private final class KernelTile: UIControl {
    let kernel: HarnessKernel
    private let logo = UIImageView()
    private let name = UILabel()
    private let note = UILabel()
    private var chosen = false

    init(_ kernel: HarnessKernel) {
        self.kernel = kernel
        super.init(frame: .zero)
        logo.image = UIImage(named: kernel.logoName)
        logo.contentMode = .scaleAspectFit
        logo.tintColor = .label
        logo.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([logo.widthAnchor.constraint(equalToConstant: 30), logo.heightAnchor.constraint(equalToConstant: 30)])
        name.text = kernel.shortName
        name.font = .preferredFont(forTextStyle: .caption1)
        name.adjustsFontForContentSizeCategory = true
        name.textAlignment = .center
        name.lineBreakMode = .byTruncatingTail
        note.font = .preferredFont(forTextStyle: .caption2)
        note.adjustsFontForContentSizeCategory = true
        note.textColor = .secondaryLabel
        note.isHidden = true
        let stack = UIStackView(arrangedSubviews: [logo, name, note])
        stack.axis = .vertical
        stack.alignment = .center
        stack.spacing = 4
        stack.isUserInteractionEnabled = false
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        NSLayoutConstraint.activate([
            stack.centerYAnchor.constraint(equalTo: centerYAnchor),
            stack.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 4),
            stack.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -4),
            stack.topAnchor.constraint(greaterThanOrEqualTo: topAnchor, constant: 8),
            heightAnchor.constraint(greaterThanOrEqualToConstant: 78)
        ])
        layer.cornerRadius = 16
        layer.cornerCurve = .continuous
        isAccessibilityElement = true
        accessibilityLabel = kernel.name
    }
    required init?(coder: NSCoder) { nil }

    func show(selected: Bool, problem: String?, enabled: Bool) {
        chosen = selected
        backgroundColor = selected ? .secondarySystemFill : .clear
        note.text = problem
        note.isHidden = problem == nil
        isEnabled = enabled
        alpha = enabled || selected ? 1 : 0.45
        accessibilityTraits = selected ? [.button, .selected] : enabled ? .button : [.button, .notEnabled]
        accessibilityValue = problem
    }

    override var isHighlighted: Bool {
        didSet { UIView.animate(withDuration: 0.12) { self.alpha = self.isHighlighted ? 0.6 : (self.isEnabled || self.chosen ? 1 : 0.45) } }
    }
}

/// 外部内核的会话配置项：模型、思考强度、模式以及内核另给的选项。
struct AcpOption {
    /// Codex 与 dsh 的完全访问预设：只作用于当前会话，不记住。
    static let fullAccess = "danger-full-access"
    struct Choice {
        let value: String
        let name: String
        let detail: String
        let group: String
    }
    let id: String
    let name: String
    let category: String
    let current: String
    let choices: [Choice]

    init(_ record: Record) {
        id = record.text("id")
        name = record.text("name")
        category = record.text("category")
        current = record.text("currentValue")
        choices = record.rows("options").map {
            Choice(value: $0.text("value"), name: $0.text("name", $0.text("value")), detail: $0.text("description"),
                   group: $0.text("groupName", $0.text("group")))
        }
    }
    var isModel: Bool { id == "model" || category == "model" }
    var isEffort: Bool { id == "thought_level" || id == "reasoning_effort" || category == "thought_level" }
    var isMode: Bool { id == "mode" || category == "mode" }
    var currentName: String { choices.first { $0.value == current }?.name ?? "" }

    /// `dsh` 的模型值是 JSON 编码的 `["路由","模型"]`，图标按真实模型取。
    static func modelId(_ value: String) -> String {
        guard value.hasPrefix("["), let data = value.data(using: .utf8),
              let pair = try? JSONSerialization.jsonObject(with: data) as? [String], pair.count == 2 else { return value }
        return pair[1]
    }

    @MainActor
    func menu(icons: Bool = false, choose: @escaping (String, String) -> Void) -> [UIMenuElement] {
        let option = self
        func action(_ choice: Choice) -> UIAction {
            let item = touchAction(.selection, title: choice.name,
                                   image: icons ? ModelIcon.image(for: Self.modelId(choice.value)) : nil,
                                   state: choice.value == option.current ? .on : .off) { _ in
                if choice.value != option.current { choose(option.id, choice.value) }
            }
            item.subtitle = choice.detail.nilIfEmpty
            return item
        }
        let groups = Dictionary(grouping: choices, by: \.group)
        if choices.count <= 12 || groups.count < 2 { return choices.map(action) }
        var seen = Set<String>()
        return choices.compactMap { choice in
            guard seen.insert(choice.group).inserted, let list = groups[choice.group] else { return nil }
            return UIMenu(title: choice.group.nilIfEmpty ?? option.name,
                          image: list.contains { $0.value == option.current } ? icon("checkmark") : nil,
                          options: .singleSelection, children: list.map(action))
        }
    }
}

/// Coda 内核的思考强度，档位与桌面滑块同一份。
enum HarnessEffort {
    static let order = ["off", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"]
    private static let labels = ["off": "关闭", "minimal": "最小", "low": "低", "medium": "中", "high": "高",
                                 "xhigh": "极高", "max": "最大", "ultra": "极致"]

    static func label(_ level: String) -> String { level.isEmpty ? "默认" : labels[level] ?? level }

    /// 模型没声明时用通用档位；只有 `off` 表示不支持调节。
    static func levels(_ declared: [String]?) -> [String] {
        let list = (declared?.isEmpty == false ? declared! : ["low", "medium", "high"]).filter { order.contains($0) }
        if list == ["off"] { return [] }
        return order.filter { list.contains($0) }
    }
}

/// 按电脑、工程和内核记住上次的模型、强度与模式，新建时作为默认值。
enum HarnessMemory {
    private static func key(_ api: API, _ directory: String, _ suffix: String) -> String {
        "coda.harness." + (api.device ?? "") + "." + directory + "." + suffix
    }
    static func kernel(_ api: API, _ directory: String) -> HarnessKernel? {
        UserDefaults.standard.string(forKey: key(api, directory, "kernel")).flatMap { HarnessKernel(rawValue: $0) }
    }
    static func setKernel(_ kernel: HarnessKernel, _ api: API, _ directory: String) {
        UserDefaults.standard.set(kernel.rawValue, forKey: key(api, directory, "kernel"))
    }
    static func choices(_ kernel: HarnessKernel, _ api: API, _ directory: String) -> [String: String] {
        UserDefaults.standard.dictionary(forKey: key(api, directory, kernel.rawValue)) as? [String: String] ?? [:]
    }
    static func save(_ values: [String: String], _ kernel: HarnessKernel, _ api: API, _ directory: String) {
        UserDefaults.standard.set(values, forKey: key(api, directory, kernel.rawValue))
    }
    /// 远程位置：上次用的主机与远端目录。
    static func place(_ api: API, _ directory: String) -> (host: String, cwd: String) {
        let saved = UserDefaults.standard.dictionary(forKey: key(api, directory, "place")) as? [String: String] ?? [:]
        return (saved["host"] ?? "", saved["cwd"] ?? "")
    }
    static func setPlace(host: String, cwd: String, _ api: API, _ directory: String) {
        UserDefaults.standard.set(["host": host, "cwd": cwd], forKey: key(api, directory, "place"))
    }
}

@MainActor
final class SessionControl {
    let relay: HarnessRelay
    let scope: RelayScope
    private(set) var epoch: String?
    private var heartbeat: Task<Void, Never>?
    private var acquiring: Task<String, Error>?
    private var version = UUID()
    /// 控制权变化：本机是否控制、原因（空串表示无需提示）。
    var changed: ((Bool, String) -> Void)?
    var active: Bool { epoch != nil }

    init(_ relay: HarnessRelay, _ scope: RelayScope) {
        self.relay = relay
        self.scope = scope
        NotificationCenter.default.addObserver(self, selector: #selector(background), name: UIApplication.didEnterBackgroundNotification, object: nil)
    }
    deinit { heartbeat?.cancel() }
    @objc private func background() { release() }

    /// 发送即接管（HD-D7）：写操作前自动申请这一会话的控制权，同时发起的写操作共用一次申请。
    /// 登记在申请任务里完成，等待者拿到结果时控制权已经生效。
    @discardableResult
    func ensure() async throws -> String {
        if let epoch { return epoch }
        if let acquiring { return try await acquiring.value }
        let token = version
        let request = Task { [weak self, relay, scope] () async throws -> String in
            let id: String
            do {
                let response = try await relay.call(scope, .take)
                guard let value = response.text("epoch").nilIfEmpty else { throw ServiceError("电脑未授予控制权") }
                id = value
            } catch {
                if let self, token == self.version { self.acquiring = nil }
                throw error
            }
            if let self, token == self.version { self.acquiring = nil }
            guard let self, token == self.version, UIApplication.shared.applicationState == .active else {
                Task { _ = try? await relay.call(scope, .release, epoch: id) }
                throw CancellationError()
            }
            self.granted(id)
            return id
        }
        acquiring = request
        return try await request.value
    }

    private func granted(_ id: String) {
        epoch = id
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
        changed?(true, "")
    }

    func release(_ reason: String = "") {
        version = UUID()
        acquiring = nil
        let old = epoch
        epoch = nil
        heartbeat?.cancel()
        heartbeat = nil
        guard let old else { return }
        changed?(false, reason)
        Task { [relay, scope] in _ = try? await relay.call(scope, .release, epoch: old) }
    }

    /// `expected` 用于终端这类必须沿用同一代控制权的连续输入，其余写操作按需自动接管。
    @discardableResult
    func send(_ action: RelayAction, _ input: Record = [:], expected: String? = nil) async throws -> Record {
        let id: String
        if let expected {
            guard expected == epoch else { throw ServiceError("控制权已变化，请重试") }
            id = expected
        } else {
            id = try await ensure()
        }
        do {
            // 电脑已按这一代控制权执行：途中交还（如切到后台）也照常返回，免得已送达的消息被当成没发出而重发。
            return try await relay.call(scope, action, input, epoch: id)
        } catch let err as ServiceError {
            if epoch == id && [401, 403, 409, 502, 503, 504].contains(err.status) { release(err.localizedDescription) }
            throw err
        }
    }

    func toggle(from page: UIViewController) {
        if active { TouchFeedback.play(.stop); release(); return }
        TouchFeedback.play(.tap)
        page.performTask { [weak self, weak page] in
            guard let self else { return }
            try await ensure()
            if let page { TouchFeedback.play(.success, from: page) }
        }
    }
}

/// 电脑给出的活动时间与会话状态，工程列表和会话列表共用。
@MainActor
private enum Activity {
    private static let stamp: ISO8601DateFormatter = {
        let format = ISO8601DateFormatter()
        format.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return format
    }()
    private static let plainStamp = ISO8601DateFormatter()
    private static let relative: RelativeDateTimeFormatter = {
        let format = RelativeDateTimeFormatter()
        format.unitsStyle = .short
        return format
    }()

    static func when(_ value: String) -> String {
        guard let date = stamp.date(from: value) ?? plainStamp.date(from: value) else { return "" }
        return relative.localizedString(for: date, relativeTo: Date())
    }

    /// 橙点等待处理，转圈进行中，蓝点表示结束后还没看过。
    static func badge(attention: Bool, running: Bool, unread: Bool) -> UIView? {
        if attention || (unread && !running) {
            let dot = UIView(frame: CGRect(x: 0, y: 0, width: 10, height: 10))
            dot.backgroundColor = attention ? .systemOrange : .systemBlue
            dot.layer.cornerRadius = 5
            dot.isAccessibilityElement = true
            dot.accessibilityLabel = attention ? "等待处理" : "未读"
            return dot
        }
        guard running else { return nil }
        let spinner = UIActivityIndicatorView(style: .medium)
        spinner.startAnimating()
        spinner.accessibilityLabel = "进行中"
        return spinner
    }
}

/// 各工程最近一次取到的会话列表（HD-D12），先显示再按修订号校验。只留在内存里，按账号和电脑隔离。
@MainActor
enum SessionCache {
    private static var owner = ""
    private static var lists: [String: (revision: String, rows: [Record])] = [:]
    /// 与桌面同一规则：运行中的会话结束时没在看，就记为未读，打开后清除。只留在内存里。
    private static var unread = Set<String>()
    private static var viewing = ""

    private static func mark(_ directory: String, _ row: Record) -> String {
        [directory, row.text("kernel"), row.text("sessionId")].joined(separator: "\n")
    }
    static func isUnread(_ directory: String, _ row: Record) -> Bool { unread.contains(mark(directory, row)) }
    static func open(_ directory: String, _ row: Record) {
        viewing = mark(directory, row)
        unread.remove(viewing)
    }
    static func close() { viewing = "" }

    private static func enter(_ api: API) {
        let current = "\(api.generation)|\(api.device ?? "")"
        if owner != current { owner = current; lists.removeAll(); unread.removeAll(); viewing = "" }
    }
    static func list(_ relay: HarnessRelay, _ directory: String) -> (revision: String, rows: [Record])? {
        enter(relay.api)
        return lists[directory]
    }
    /// 电脑按修订号比较，没变化时只回 `unchanged`。返回列表是否有变化。
    @discardableResult
    static func fetch(_ relay: HarnessRelay, _ directory: String) async throws -> Bool {
        let scope = RelayScope(vendor: "", directory: directory, sessionId: "")
        let known = list(relay, directory)
        let result = try await relay.call(scope, .sessions, ["since": known?.revision ?? ""])
        try relay.api.validate()
        if result.flag("unchanged") { return false }
        enter(relay.api)
        let rows = result.rows("sessions")
        let ran = Set((known?.rows ?? []).filter { $0.flag("running") }.map { mark(directory, $0) })
        for row in rows {
            let id = mark(directory, row)
            if row.flag("running") { unread.remove(id) } else if ran.contains(id), id != viewing { unread.insert(id) }
        }
        lists[directory] = (result.text("revision"), rows)
        return true
    }
    /// 本机刚改过会话时不沿用旧修订号，下次一定取回完整列表。
    static func expire(_ relay: HarnessRelay, _ directory: String) {
        if let known = list(relay, directory) { lists[directory] = ("", known.rows) }
    }
}

/// Harness 只走接力（HD-D1、HD-D2）：进入即列出电脑上的工程，远程主机与终端放在顶栏。
final class HarnessPage: ListPage {
    private let api: API
    private var pairing: Task<Void, Never>?
    /// 正在等待批准的校验码和它首次出现的时间。
    private var waiting: (code: String, since: Date)?
    private var relay: HarnessRelay?
    private var projects: [Record] = []
    private var checking: Task<Void, Never>?

    init(_ api: API) {
        self.api = api
        super.init("Harness", empty: "在电脑 Harness 中打开工程")
        source = { [weak self] in try await self?.loadRelay() ?? [] }
        let hosts = buttonItem("terminal", "远程主机与终端") { [weak self] in
            guard let self, let relay else { return }
            push(HostPage(relay))
        }
        hosts.isEnabled = false
        navigationItem.rightBarButtonItem = hosts
    }
    required init?(coder: NSCoder) { nil }
    deinit { pairing?.cancel(); checking?.cancel() }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        if waiting != nil && pairing == nil { reload() }
        else if let relay, !sections.isEmpty {
            // 从会话列表返回：先用已有缓存更新，再补齐还没取到的工程。
            sections = build(relay)
            checkActivity(relay)
        }
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        pairing?.cancel()
        pairing = nil
        checking?.cancel()
    }

    private func loadRelay() async throws -> [Section] {
        pairing?.cancel()
        let result: RelayPair
        do { result = try await RelayTicket.pair(api) }
        catch let error as ServiceError where error.status == 404 { throw ServiceError("请更新电脑端 Coda") }
        catch {
            // 被拒绝或断开后校验码已失效，清掉旧码，改为显示错误和「重新加载」。
            if waiting != nil, !Task.isCancelled {
                waiting = nil
                sections = []
            }
            throw error
        }
        try Task.checkCancellation()
        if result.status == "pending" {
            let code = result.code ?? ""
            // 电脑换了新码就重新计时，切到后台再回来也不会误判过期。
            if waiting?.code != code { waiting = (code, Date()) }
            guard let waiting, Date().timeIntervalSince(waiting.since) < 175 else {
                self.waiting = nil
                return [Section("校验码已过期", [Item("重新发起", symbol: "arrow.clockwise", accessory: UITableViewCell.AccessoryType.none) { [weak self] in
                    self?.reload()
                }])]
            }
            pairing = Task { [weak self] in
                try? await Task.sleep(for: .seconds(3))
                if !Task.isCancelled && self?.viewIfLoaded?.window != nil { self?.reload() }
            }
            return [Section("在电脑上核对", [Item(code, "设置 → 设备互联", symbol: "lock.shield")])]
        }
        waiting = nil
        guard result.status == "ready", let ticket = result.ticket?.nilIfEmpty else { throw ServiceError("请重新申请可信设备授权") }
        let relay = HarnessRelay(api: api, ticket: ticket)
        self.relay = relay
        navigationItem.rightBarButtonItem?.isEnabled = true
        projects = try await relay.call(.global, .projects).rows("projects")
        checkActivity(relay)
        return build(relay)
    }

    private func build(_ relay: HarnessRelay) -> [Section] {
        [Section("", projects.map { project in
            let directory = project.text("directory")
            let name = project.text("name", (directory as NSString).lastPathComponent)
            // 电脑已按最近活动排序，第一条就是最新的。
            let latest = active(relay, directory).first?.text("modified")
            let detail = [latest.map(Activity.when)?.nilIfEmpty, directory].compactMap { $0 }.joined(separator: " · ")
            return Item(name, detail, symbol: "folder", id: directory) { [weak self] in
                self?.push(ProjectPage(relay, directory: directory, name: name))
            }
        })]
    }

    private func active(_ relay: HarnessRelay, _ directory: String) -> [Record] {
        SessionCache.list(relay, directory)?.rows.filter { !$0.flag("archived") } ?? []
    }

    /// 工程列表先出来，再逐个补上最近活动和进行中标记，同时为会话列表备好缓存。最多三个工程同时读取。
    private func checkActivity(_ relay: HarnessRelay) {
        checking?.cancel()
        let directories = projects.map { $0.text("directory") }
        checking = Task { [weak self] in
            await withTaskGroup(of: Void.self) { group in
                for lane in 0..<3 {
                    group.addTask { @MainActor [weak self] in
                        for index in stride(from: lane, to: directories.count, by: 3) {
                            guard !Task.isCancelled else { return }
                            guard (try? await SessionCache.fetch(relay, directories[index])) == true,
                                  let self, !Task.isCancelled, self.relay?.ticket == relay.ticket, !sections.isEmpty else { continue }
                            sections = build(relay)
                        }
                    }
                }
            }
        }
    }

    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = super.tableView(tableView, cellForRowAt: indexPath)
        cell.accessoryView = nil
        let id = sections[indexPath.section].items[indexPath.row].id
        if let relay, !id.isEmpty {
            let rows = active(relay, id)
            cell.accessoryView = Activity.badge(attention: rows.contains { $0.flag("attention") }, running: rows.contains { $0.flag("running") },
                                                unread: rows.contains { SessionCache.isUnread(id, $0) })
        }
        return cell
    }
}

/// 一个工程的全部会话（HD-D3），各内核合并，按最近活动排序。
private final class ProjectPage: ListPage, UISearchResultsUpdating {
    let relay: HarnessRelay
    let directory: String
    private var rows: [Record] { SessionCache.list(relay, directory)?.rows ?? [] }
    /// 界面上这份列表的修订号。缓存也会被工程列表更新，不能只看自己这次有没有取到变化。
    private var shown = ""
    private var polling: Task<Void, Never>?
    private var appeared = false
    private var showArchived = false
    private let search = UISearchController(searchResultsController: nil)
    private var term = ""
    init(_ relay: HarnessRelay, directory: String, name: String) {
        self.relay = relay
        self.directory = directory
        super.init(name, empty: "还没有会话")
        source = { [weak self] in
            guard let self else { return [] }
            try await SessionCache.fetch(relay, directory)
            return build()
        }
        if !rows.isEmpty { sections = build() }
        navigationItem.rightBarButtonItems = [
            buttonItem("plus", "新建会话") { [weak self] in self?.create() },
            buttonItem("arrow.triangle.branch", "Git 变更") { [weak self] in self?.changes() },
            buttonItem("folder", "文件") { [weak self] in
                guard let self else { return }
                push(FilesPage(relay, directory: directory))
            }
        ]
        search.searchResultsUpdater = self
        search.obscuresBackgroundDuringPresentation = false
        search.searchBar.placeholder = "搜索会话"
        navigationItem.searchController = search
        // 系统默认放在屏幕底部，会被模块底栏挡住。
        navigationItem.preferredSearchBarPlacement = .stacked
    }

    func updateSearchResults(for searchController: UISearchController) {
        let next = searchController.searchBar.text?.trimmed ?? ""
        guard next != term else { return }
        term = next
        sections = build()
        showEmpty()
    }

    private func showEmpty() {
        guard sections.isEmpty else { tableView.backgroundView = nil; return }
        var state = term.isEmpty ? UIContentUnavailableConfiguration.empty() : .search()
        state.text = term.isEmpty ? emptyMessage : "没有匹配的会话"
        tableView.backgroundView = state.makeContentView()
    }
    required init?(coder: NSCoder) { nil }
    deinit { polling?.cancel() }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        if appeared {
            // 刚看过的会话先按最新状态更新，再恢复未读判断。
            Task { [weak self] in
                await self?.refresh()
                if self?.viewIfLoaded?.window != nil { SessionCache.close() }
            }
        }
        appeared = true
        polling?.cancel()
        polling = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(6))
                guard !Task.isCancelled, let self, viewIfLoaded?.window != nil else { return }
                await refresh()
            }
        }
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        polling?.cancel()
        polling = nil
    }

    /// 后台刷新不打扰：失败时保留当前列表，下一轮再取。
    private func refresh() async {
        guard (try? await SessionCache.fetch(relay, directory)) != nil,
              SessionCache.list(relay, directory)?.revision != shown else { return }
        sections = build()
        showEmpty()
    }

    /// 不同内核的会话编号可能相同，行以「内核:编号」区分。
    private func key(_ row: Record) -> String { row.text("kernel") + ":" + row.text("sessionId") }

    /// 与桌面左栏相同：已归档的会话收在最后一组，点开才列出。
    private func build() -> [Section] {
        shown = SessionCache.list(relay, directory)?.revision ?? ""
        let item = { [self] (row: Record) -> Item? in
            guard let kernel = HarnessKernel(rawValue: row.text("kernel")) else { return nil }
            let when = Activity.when(row.text("modified"))
            let detail = kernel.isRemote ? ["远程", when].filter { !$0.isEmpty }.joined(separator: " · ") : when
            return Item(row.text("title", "新对话"), detail, symbol: kernel.logoName,
                        id: key(row)) { [weak self] in self?.open(row, kernel) }
        }
        if !term.isEmpty {
            // 搜索时已归档的会话直接列出，不必先展开。
            let found = rows.filter { $0.text("title").range(of: term, options: [.caseInsensitive, .diacriticInsensitive, .widthInsensitive]) != nil }
            let open = found.filter { !$0.flag("archived") }.compactMap(item), old = found.filter { $0.flag("archived") }.compactMap(item)
            return [Section("", open), Section("已归档", old)].filter { !$0.items.isEmpty }
        }
        let active = rows.filter { !$0.flag("archived") }.compactMap(item)
        let archived = rows.filter { $0.flag("archived") }.compactMap(item)
        var result = active.isEmpty ? [] : [Section("", active)]
        if !archived.isEmpty {
            let toggle = Item("已归档 \(archived.count)", "", symbol: showArchived ? "chevron.down" : "chevron.right",
                              accessory: UITableViewCell.AccessoryType.none) { [weak self] in
                guard let self else { return }
                showArchived.toggle()
                sections = build()
            }
            result.append(Section("", [toggle] + (showArchived ? archived : [])))
        }
        return result
    }

    private func row(at indexPath: IndexPath) -> Record? {
        guard sections.indices.contains(indexPath.section),
              sections[indexPath.section].items.indices.contains(indexPath.row) else { return nil }
        let id = sections[indexPath.section].items[indexPath.row].id
        return id.isEmpty ? nil : rows.first { key($0) == id }
    }

    override func tableView(_ tableView: UITableView,
                            trailingSwipeActionsConfigurationForRowAt indexPath: IndexPath) -> UISwipeActionsConfiguration? {
        guard let row = row(at: indexPath), let kernel = HarnessKernel(rawValue: row.text("kernel")) else { return nil }
        let archived = row.flag("archived")
        let archive = UIContextualAction(style: .normal, title: archived ? "恢复" : "归档") { [weak self] _, _, done in
            TouchFeedback.play(.selection)
            self?.manage(row, kernel, .archive, ["archived": !archived])
            done(true)
        }
        archive.image = icon(archived ? "tray.and.arrow.up" : "archivebox")
        let remove = UIContextualAction(style: .destructive, title: "删除") { [weak self] _, _, done in
            self?.confirmRemove(row, kernel)
            done(false)
        }
        remove.image = icon("trash")
        return UISwipeActionsConfiguration(actions: [remove, archive])
    }

    override func tableView(_ tableView: UITableView, contextMenuConfigurationForRowAt indexPath: IndexPath,
                            point: CGPoint) -> UIContextMenuConfiguration? {
        guard let row = row(at: indexPath), let kernel = HarnessKernel(rawValue: row.text("kernel")) else { return nil }
        let archived = row.flag("archived")
        return UIContextMenuConfiguration(identifier: nil, previewProvider: nil) { [weak self] _ in
            var items: [UIMenuElement] = []
            if kernel == .coda || kernel == .codex || kernel.isRemote {
                items.append(touchAction(title: "重命名", image: icon("pencil")) { _ in self?.rename(row, kernel) })
            }
            items.append(touchAction(.selection, title: archived ? "恢复" : "归档",
                                     image: icon(archived ? "tray.and.arrow.up" : "archivebox")) { _ in
                self?.manage(row, kernel, .archive, ["archived": !archived])
            })
            items.append(touchAction(title: "删除", image: icon("trash"), attributes: .destructive) { _ in
                self?.confirmRemove(row, kernel)
            })
            return UIMenu(children: items)
        }
    }

    /// 管理操作与桌面左栏共用电脑上的同一份数据，做完立即重新取列表。
    private func manage(_ row: Record, _ kernel: HarnessKernel, _ action: RelayAction, _ input: Record = [:]) {
        let target = RelayScope(vendor: kernel.vendor, directory: directory, sessionId: row.text("sessionId"))
        performTask { [weak self] in
            guard let self else { return }
            _ = try await relay.call(target, action, input)
            SessionCache.expire(relay, directory)
            await refresh()
        }
    }

    private func rename(_ row: Record, _ kernel: HarnessKernel) {
        let alert = UIAlertController(title: "重命名", message: nil, preferredStyle: .alert)
        alert.addTextField { field in
            field.text = row.text("title")
            field.clearButtonMode = .whileEditing
        }
        alert.addAction(dialogAction(title: "取消", style: .cancel))
        alert.addAction(dialogAction(title: "保存", style: .default) { [weak self, weak alert] _ in
            guard let name = alert?.textFields?.first?.text?.trimmed, !name.isEmpty else { return }
            self?.manage(row, kernel, .rename, ["name": String(name.prefix(80))])
        })
        present(alert, animated: true)
    }

    /// 确认文案与桌面一致：远程会话说明终端会一并结束、远端记录保留。
    private func confirmRemove(_ row: Record, _ kernel: HarnessKernel) {
        let title: String
        let message: String
        switch kernel {
        case .coda:
            title = "移除历史对话"
            message = "确定要移除历史对话「\(row.text("title", "未命名对话"))」吗？此操作不可撤销。"
        case .agy, .dsh, .codex:
            title = "移除会话"
            message = "是否移除会话？"
        default:
            title = "删除 \(kernel.name) 会话"
            message = row.flag("open")
                ? "删除后列表不再显示这个会话，远端终端里的 \(kernel.name) 会一并结束。远端的会话记录保留。"
                : "删除后列表不再显示这个会话。远端的会话记录保留。"
        }
        let alert = UIAlertController(title: title, message: message, preferredStyle: .alert)
        alert.addAction(dialogAction(title: "取消", style: .cancel))
        alert.addAction(dialogAction(title: "删除", style: .destructive) { [weak self] _ in
            self?.manage(row, kernel, .remove)
        })
        present(alert, animated: true)
    }

    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = super.tableView(tableView, cellForRowAt: indexPath)
        cell.accessoryView = nil
        guard sections.indices.contains(indexPath.section), sections[indexPath.section].items.indices.contains(indexPath.row),
              var config = cell.contentConfiguration as? UIListContentConfiguration else { return cell }
        let id = sections[indexPath.section].items[indexPath.row].id
        config.imageProperties.maximumSize = CGSize(width: 26, height: 26)
        config.imageProperties.reservedLayoutSize = CGSize(width: 30, height: 30)
        config.imageProperties.cornerRadius = 0
        config.imageProperties.tintColor = .label
        cell.contentConfiguration = config
        guard let row = rows.first(where: { key($0) == id }) else { return cell }
        cell.accessoryView = Activity.badge(attention: row.flag("attention"), running: row.flag("running"),
                                            unread: SessionCache.isUnread(directory, row))
        return cell
    }

    private func open(_ row: Record, _ kernel: HarnessKernel) {
        let target = RelayScope(vendor: kernel.vendor, directory: directory, sessionId: row.text("sessionId"))
        SessionCache.open(directory, row)
        if kernel.isRemote {
            push(TuiPage(relay, target, title: row.text("title", "新对话"), kernel: kernel))
        } else {
            push(CodingPage(relay, target, title: row.text("title", "新对话"), kernel: kernel))
        }
    }

    private func create() {
        TouchFeedback.play(.tap)
        sheet(NewSessionPage(relay, directory: directory) { [weak self] page in
            self?.push(page)
        }, medium: true)
    }

    private func changes() {
        push(gitChangesPage(relay, directory: directory))
    }
}

/// 新建窗口（HD-D4、HD-D5）：选位置、内核、模型、思考强度和权限，点「开始」进入对话。
/// 本机外部内核的模型目录来自会话，选中时由电脑预建会话并由本机控制，取消或换内核即关闭。
/// 远程 TUI 在所选主机与目录开终端，模型和强度作为启动参数。
private final class NewSessionPage: UIViewController, UITextFieldDelegate {
    private let relay: HarnessRelay
    private let directory: String
    private let started: (UIViewController) -> Void
    private var kernel: HarnessKernel
    private var available: [String: Record] = [:]
    private var control: SessionControl?
    private var snapshot: Record = [:]
    private var options: [AcpOption] = []
    private var settings: Record = [:]
    private var models: [ClientModel] = []
    private var codaModel = ""
    private var codaEffort = ""
    private var codaMode = ""
    private var hosts: [Record] = []
    private var hostId = ""
    private var tuiModel = ""
    private var tuiEffort = ""
    private var launched = false
    /// 窗口已关闭（没开始）：还在途中的预建、套用和开始都作废。
    private var closed = false
    /// 上次准备失败：允许再点同一个内核重试。
    private var prepareFailed = false
    private var generation = UUID()
    private var loading = 0 { didSet { refresh() } }

    private let stack = UIStackView()
    private let place = UISegmentedControl(items: ["本机", "远程"])
    private let kernelRow = UIStackView()
    private var tiles: [KernelTile] = []
    private let hostButton = UIButton(type: .system)
    private let cwdField = UITextField()
    private let modelButton = UIButton(type: .system)
    private let effortButton = UIButton(type: .system)
    private let permissionButton = UIButton(type: .system)
    private var hostRow: UIView!
    private var cwdRow: UIView!
    private var modelRow: UIView!
    private var effortRow: UIView!
    private var permissionRow: UIView!
    private let startButton = UIButton(configuration: .filled())
    private let spinner = UIActivityIndicatorView(style: .medium)

    init(_ relay: HarnessRelay, directory: String, started: @escaping (UIViewController) -> Void) {
        self.relay = relay
        self.directory = directory
        self.started = started
        kernel = HarnessMemory.kernel(relay.api, directory) ?? .coda
        super.init(nibName: nil, bundle: nil)
        title = "新建会话"
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        let scroll = UIScrollView()
        scroll.alwaysBounceVertical = true
        scroll.keyboardDismissMode = .interactive
        scroll.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(scroll)
        stack.axis = .vertical
        stack.spacing = 14
        stack.translatesAutoresizingMaskIntoConstraints = false
        scroll.addSubview(stack)
        NSLayoutConstraint.activate([
            scroll.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
            scroll.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor),
            scroll.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            scroll.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            stack.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor, constant: 8),
            stack.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor, constant: -20),
            stack.leadingAnchor.constraint(equalTo: scroll.frameLayoutGuide.leadingAnchor, constant: 20),
            stack.trailingAnchor.constraint(equalTo: scroll.frameLayoutGuide.trailingAnchor, constant: -20)
        ])
        place.selectedSegmentIndex = kernel.isRemote ? 1 : 0
        place.addAction(UIAction { [weak self] _ in self?.switchPlace() }, for: .valueChanged)
        stack.addArrangedSubview(place)
        kernelRow.axis = .horizontal
        kernelRow.distribution = .fillEqually
        kernelRow.spacing = 8
        stack.addArrangedSubview(kernelRow)
        stack.setCustomSpacing(20, after: kernelRow)
        hostRow = row("主机", hostButton)
        stack.addArrangedSubview(hostRow)
        cwdField.placeholder = "远端目录的绝对路径"
        cwdField.font = .monospacedSystemFont(ofSize: 15, weight: .regular)
        cwdField.autocapitalizationType = .none
        cwdField.autocorrectionType = .no
        cwdField.spellCheckingType = .no
        cwdField.clearButtonMode = .whileEditing
        cwdField.returnKeyType = .done
        cwdField.textAlignment = .right
        cwdField.delegate = self
        cwdField.addAction(UIAction { [weak self] _ in self?.refresh() }, for: .editingChanged)
        cwdRow = row("目录", cwdField)
        stack.addArrangedSubview(cwdRow)
        modelRow = row("模型", modelButton)
        stack.addArrangedSubview(modelRow)
        effortRow = row("思考强度", effortButton)
        stack.addArrangedSubview(effortRow)
        permissionRow = row("权限", permissionButton)
        stack.addArrangedSubview(permissionRow)
        startButton.configurationUpdateHandler = { button in
            var style = UIButton.Configuration.filled()
            style.title = "开始"
            style.cornerStyle = .capsule
            style.baseBackgroundColor = .label
            style.baseForegroundColor = .systemBackground
            style.buttonSize = .large
            button.configuration = style
        }
        startButton.addAction(touchAction(.press) { [weak self] _ in self?.start() }, for: .touchUpInside)
        startButton.heightAnchor.constraint(equalToConstant: 50).isActive = true
        stack.setCustomSpacing(24, after: permissionRow)
        stack.addArrangedSubview(startButton)
        let progress = UIBarButtonItem(customView: spinner)
        progress.hidesSharedBackground = true
        navigationItem.rightBarButtonItem = progress
        buildTiles()
        loadKernels()
        select(kernel, initial: true)
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        if !launched && (navigationController?.isBeingDismissed ?? isBeingDismissed) {
            closed = true
            generation = UUID()
            discard()
        }
    }

    func textFieldShouldReturn(_ textField: UITextField) -> Bool {
        textField.resignFirstResponder()
        return true
    }

    private func row(_ label: String, _ control: UIView) -> UIView {
        let name = UILabel()
        name.text = label
        name.font = .preferredFont(forTextStyle: .body)
        name.adjustsFontForContentSizeCategory = true
        name.textColor = .secondaryLabel
        name.setContentHuggingPriority(.required, for: .horizontal)
        name.setContentCompressionResistancePriority(.required, for: .horizontal)
        if let button = control as? UIButton {
            var config = UIButton.Configuration.gray()
            config.cornerStyle = .capsule
            config.imagePadding = 6
            config.titleLineBreakMode = .byTruncatingTail
            button.configuration = config
            button.showsMenuAsPrimaryAction = true
            button.preferredMenuElementOrder = .fixed
            button.addAction(UIAction { _ in TouchFeedback.play(.tap) }, for: .menuActionTriggered)
        }
        control.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        let spacer = UIView()
        spacer.setContentHuggingPriority(.defaultLow, for: .horizontal)
        let line = UIStackView(arrangedSubviews: control is UITextField ? [name, control] : [name, spacer, control])
        line.alignment = .center
        line.spacing = 12
        line.heightAnchor.constraint(greaterThanOrEqualToConstant: 44).isActive = true
        return line
    }

    private var remote: Bool { place.selectedSegmentIndex == 1 }

    private func buildTiles() {
        for tile in tiles { tile.removeFromSuperview() }
        tiles = (remote ? HarnessKernel.remote : HarnessKernel.local).map { item in
            let tile = KernelTile(item)
            tile.addAction(UIAction { [weak self] _ in self?.tap(item) }, for: .touchUpInside)
            kernelRow.addArrangedSubview(tile)
            return tile
        }
    }

    private func switchPlace() {
        TouchFeedback.play(.selection)
        buildTiles()
        let list = remote ? HarnessKernel.remote : HarnessKernel.local
        let saved = HarnessMemory.kernel(relay.api, directory)
        let next = saved.flatMap { list.contains($0) ? $0 : nil } ?? list[0]
        select(problem(next) == nil ? next : list[0], initial: true)
    }

    private func loadKernels() {
        Task { [weak self, relay] in
            guard let list = try? await relay.call(.global, .kernels).rows("kernels"), let self else { return }
            available = Dictionary(list.map { ($0.text("vendor"), $0) }, uniquingKeysWith: { a, _ in a })
            if problem(kernel) != nil { select(.coda) } else { refresh() }
        }
    }

    /// 本机内核不可用时说明原因；Coda 和远程 TUI 始终可选（远端 CLI 是否装好在开始时才知道）。
    private func problem(_ item: HarnessKernel) -> String? {
        guard item != .coda, !item.isRemote, let info = available[item.rawValue] else { return nil }
        if !info.flag("available") { return "未安装" }
        return info.text("auth") == "authRequired" ? "需登录" : nil
    }

    private func tap(_ item: HarnessKernel) {
        if problem(item) == "需登录" { login(item) } else { select(item) }
    }

    /// 内核登录（HD-D11）：需要浏览器的步骤在电脑上打开；设备码流程把验证码和网址交给手机。
    private func login(_ item: HarnessKernel) {
        guard !launched else { return }
        let methods = available[item.rawValue]?.rows("authMethods") ?? []
        guard !methods.isEmpty else {
            showError(ServiceError("请在电脑上登录 \(item.name)"))
            return
        }
        TouchFeedback.play(.tap)
        let sheet = UIAlertController(title: "登录 \(item.name)", message: "需要浏览器的步骤会在电脑上打开。", preferredStyle: .actionSheet)
        for method in methods {
            sheet.addAction(dialogAction(title: method.text("name", method.text("id")), style: .default) { [weak self] _ in
                self?.authenticate(item, method.text("id"))
            })
        }
        sheet.addAction(dialogAction(title: "取消", style: .cancel))
        sheet.popoverPresentationController?.sourceView = tiles.first { $0.kernel == item }
        present(sheet, animated: true)
    }

    private func authenticate(_ item: HarnessKernel, _ method: String) {
        loading += 1
        performTask { [weak self] in
            guard let self else { return }
            defer { loading -= 1 }
            let scope = RelayScope(vendor: item.rawValue, directory: directory, sessionId: "")
            let result = try await relay.call(scope, .login, ["methodId": method])
            let code = result.text("userCode")
            let link = URL(string: result.text("verificationUrl")).flatMap { $0.scheme == "https" ? $0 : nil }
            let message = !code.isEmpty
                ? "在验证页面输入 \(code)。"
                : result.flag("opened") ? "已在电脑上打开登录页，请在电脑上完成登录。" : ""
            if !message.isEmpty {
                let alert = UIAlertController(title: "登录 \(item.name)", message: message, preferredStyle: .alert)
                if let link, !code.isEmpty {
                    alert.addAction(dialogAction(title: "拷贝验证码并打开", style: .default) { _ in
                        UIPasteboard.general.string = code
                        UIApplication.shared.open(link)
                    })
                }
                alert.addAction(dialogAction(title: "好", style: .cancel))
                present(alert, animated: true)
            }
            watchLogin(item)
        }
    }

    /// 登录在电脑或网页上完成后，内核状态随之变化：每隔几秒复查，最多三分钟。
    private func watchLogin(_ item: HarnessKernel) {
        Task { [weak self] in
            for _ in 0..<60 {
                guard let self, viewIfLoaded?.window != nil, !launched else { return }
                if let list = try? await relay.call(.global, .kernels).rows("kernels") {
                    available = Dictionary(list.map { ($0.text("vendor"), $0) }, uniquingKeysWith: { a, _ in a })
                    refresh()
                    if problem(item) == nil {
                        TouchFeedback.play(.success)
                        if !kernel.isRemote { select(item) }
                        return
                    }
                }
                try? await Task.sleep(for: .seconds(3))
            }
        }
    }

    private func select(_ item: HarnessKernel, initial: Bool = false) {
        guard initial || item != kernel || prepareFailed, problem(item) == nil, !launched, !closed else { return }
        if !initial { TouchFeedback.play(.selection) }
        prepareFailed = false
        discard()
        if item.isRemote != remote {
            place.selectedSegmentIndex = item.isRemote ? 1 : 0
            buildTiles()
        }
        kernel = item
        generation = UUID()
        options = []
        settings = [:]
        snapshot = [:]
        refresh()
        let token = generation
        loading += 1
        performTask { [weak self] in
            guard let self else { return }
            defer { loading -= 1 }
            do {
                if item == .coda { try await prepareCoda(token) }
                else if item.isRemote { try await prepareRemote(token) }
                else { try await prepareDraft(item, token) }
            } catch {
                if token == generation {
                    prepareFailed = true
                    refresh()
                }
                throw error
            }
            refresh()
        }
    }

    private func prepareCoda(_ token: UUID) async throws {
        let list = try await relay.api.models(includeCustom: true)
        guard token == generation else { return }
        models = list
        let saved = HarnessMemory.choices(.coda, relay.api, directory)
        if codaModel.isEmpty || !list.contains(where: { $0.modelId == codaModel }) {
            codaModel = list.first { $0.modelId == saved["model"] }?.modelId ?? list.first?.modelId ?? ""
        }
        let levels = HarnessEffort.levels(list.first { $0.modelId == codaModel }?.reasoningLevels)
        codaEffort = levels.contains(saved["effort"] ?? "") ? saved["effort"] ?? "" : ""
        if codaMode.isEmpty {
            let mode = try? await CodaPermission.load(relay, directory)
            guard token == generation else { return }
            codaMode = mode ?? ""
        }
        if list.isEmpty { throw ServiceError("电脑账号没有可用模型") }
    }

    /// 远程位置：主机列表与本工程在各主机上的默认目录；上次用过的主机和目录优先。
    private func prepareRemote(_ token: UUID) async throws {
        if hosts.isEmpty {
            let scope = RelayScope(vendor: "tui", directory: directory, sessionId: "")
            let list = try await relay.call(scope, .hosts).rows("hosts")
            guard token == generation else { return }
            hosts = list
            let last = HarnessMemory.place(relay.api, directory)
            let saved = list.first { $0.text("hostId") == last.host }
            let chosen = saved ?? list.first { $0.text("status") == "connected" } ?? list.first
            hostId = chosen?.text("hostId") ?? ""
            cwdField.text = (saved != nil ? last.cwd.nilIfEmpty : nil) ?? chosen?.text("cwd") ?? ""
            if list.isEmpty { throw ServiceError("请先在电脑 Harness 中添加远程主机") }
        }
        guard token == generation else { return }
        let saved = HarnessMemory.choices(kernel, relay.api, directory)
        let choices = TuiModels.choices(relay.api, hostId: hostId, kernel: kernel)
        tuiModel = choices.first { $0.value == saved["model"] }?.value ?? ""
        let levels = TuiModels.efforts(tuiModel, kernel: kernel)
        tuiEffort = levels.contains(saved["effort"] ?? "") ? saved["effort"] ?? "" : ""
    }

    /// 预建会话后，按本工程上次的选择依次套用模型、强度和模式（换模型可能重置强度，所以按顺序来）。
    private func prepareDraft(_ item: HarnessKernel, _ token: UUID) async throws {
        let scope = RelayScope(vendor: item.rawValue, directory: directory, sessionId: "")
        let made = try await relay.call(scope, .create)
        guard let id = made.text("sessionId").nilIfEmpty else { throw ServiceError("电脑未创建会话") }
        let session = SessionControl(relay, RelayScope(vendor: item.rawValue, directory: directory, sessionId: id))
        guard token == generation, !launched else {
            Task { [relay] in _ = try? await relay.call(session.scope, .discard) }
            return
        }
        control = session
        apply(made)
        let saved = HarnessMemory.choices(item, relay.api, directory)
        for (key, pick) in [("model", \AcpOption.isModel), ("effort", \AcpOption.isEffort), ("mode", \AcpOption.isMode)] {
            guard token == generation, let option = options.first(where: { $0[keyPath: pick] }),
                  let value = saved[key], value != option.current, value != AcpOption.fullAccess,
                  option.choices.contains(where: { $0.value == value }) else { continue }
            let view = try await session.send(.config, ["configId": option.id, "value": value])
            // 套用途中关窗或换了内核：预建会话已丢弃，这次发送重新拿到的控制权随即交还。
            guard token == generation else {
                session.release()
                return
            }
            apply(view)
        }
    }

    private func apply(_ view: Record) {
        snapshot = view
        options = view.rows("configOptions").map(AcpOption.init)
        if let next = view["settings"] as? Record { settings = next }
        refresh()
    }

    private func configure(_ input: Record) {
        guard let control, loading == 0 else { return }
        let token = generation
        loading += 1
        performTask { [weak self] in
            guard let self else { return }
            defer { loading -= 1 }
            let view = try await control.send(.config, input)
            if token == generation { apply(view) }
        }
    }

    private func discard() {
        guard let control else { return }
        self.control = nil
        control.release()
        Task { [relay] in _ = try? await relay.call(control.scope, .discard) }
    }

    private var cwd: String { cwdField.text?.trimmed ?? "" }

    /// 窗口高度随当前内核的选项行数变化，「开始」始终露出。
    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        guard let sheet = navigationController?.sheetPresentationController else { return }
        sheet.detents = [.custom(identifier: .init("content")) { [weak self] context in
            guard let self else { return nil }
            let width = max(0, view.bounds.width - 40)
            let size = stack.systemLayoutSizeFitting(CGSize(width: width, height: 0), withHorizontalFittingPriority: .required,
                                                     verticalFittingPriority: .fittingSizeLevel)
            return min(context.maximumDetentValue, max(context.maximumDetentValue * 0.5, size.height + 110))
        }, .large()]
    }

    private func refresh() {
        guard isViewLoaded else { return }
        for tile in tiles {
            let issue = problem(tile.kernel)
            tile.show(selected: tile.kernel == kernel, problem: issue,
                      enabled: (issue == nil || issue == "需登录") && !launched && !closed)
        }
        let busy = loading > 0
        busy ? spinner.startAnimating() : spinner.stopAnimating()
        place.isEnabled = !launched
        hostRow.isHidden = !kernel.isRemote
        cwdRow.isHidden = !kernel.isRemote
        defer {
            if let sheet = navigationController?.sheetPresentationController {
                sheet.animateChanges { sheet.invalidateDetents() }
            }
        }
        let ready: Bool
        switch kernel {
        case .coda: ready = !codaModel.isEmpty
        case _ where kernel.isRemote: ready = !hostId.isEmpty && cwd.hasPrefix("/")
        default: ready = control != nil
        }
        startButton.isEnabled = !busy && !launched && ready
        if kernel == .coda { refreshCoda(busy) }
        else if kernel.isRemote { refreshRemote(busy) }
        else { refreshDraft(busy) }
    }

    private func refreshCoda(_ busy: Bool) {
        let model = models.first { $0.modelId == codaModel }
        modelRow.isHidden = false
        setChoice(modelButton, model?.label ?? (busy ? "…" : "选择模型"), image: ModelIcon.image(for: codaModel))
        modelButton.menu = UIMenu(children: ModelMenu.choices(models, selected: codaModel) { [weak self] id in
            guard let self else { return }
            codaModel = id
            if !HarnessEffort.levels(models.first { $0.modelId == id }?.reasoningLevels).contains(codaEffort) { codaEffort = "" }
            refresh()
        })
        modelButton.isEnabled = !models.isEmpty
        let levels = HarnessEffort.levels(model?.reasoningLevels)
        effortRow.isHidden = levels.isEmpty
        setChoice(effortButton, HarnessEffort.label(codaEffort))
        effortButton.menu = effortMenu(levels, current: codaEffort) { [weak self] level in self?.codaEffort = level }
        effortButton.isEnabled = true
        permissionRow.isHidden = codaMode.isEmpty
        setChoice(permissionButton, CodaPermission.label(codaMode))
        permissionButton.menu = UIMenu(title: "所有 Coda 会话共用", children: CodaPermission.choices(codaMode, relay, directory, from: self) { [weak self] mode in
            self?.codaMode = mode
            self?.refresh()
        })
        permissionButton.isEnabled = !busy
    }

    private func refreshRemote(_ busy: Bool) {
        let host = hosts.first { $0.text("hostId") == hostId }
        setChoice(hostButton, host?.text("alias") ?? (busy ? "…" : "选择主机"), image: icon("server.rack"))
        hostButton.menu = UIMenu(options: .singleSelection, children: hosts.map { item in
            let id = item.text("hostId")
            let action = touchAction(.selection, title: item.text("alias", id), state: id == hostId ? .on : .off) { [weak self] _ in
                guard let self, id != hostId else { return }
                hostId = id
                cwdField.text = item.text("cwd")
                let choices = TuiModels.choices(relay.api, hostId: id, kernel: kernel)
                if !choices.contains(where: { $0.value == self.tuiModel }) { tuiModel = "" }
                refresh()
            }
            action.subtitle = item.text("status") == "connected" ? "已连接" : "未连接"
            return action
        })
        hostButton.isEnabled = !hosts.isEmpty && !busy
        let choices = TuiModels.choices(relay.api, hostId: hostId, kernel: kernel)
        modelRow.isHidden = choices.isEmpty
        let label = choices.first { $0.value == tuiModel }?.label ?? "默认"
        setChoice(modelButton, label, image: ModelIcon.image(for: tuiModel))
        modelButton.menu = UIMenu(options: .singleSelection, children: choices.map { choice in
            let action = touchAction(.selection, title: choice.label, image: ModelIcon.image(for: choice.value),
                                     state: (TuiModels.isDefault(choice.value) ? "" : choice.value) == tuiModel ? .on : .off) { [weak self] _ in
                guard let self else { return }
                tuiModel = TuiModels.isDefault(choice.value) ? "" : choice.value
                if !TuiModels.efforts(tuiModel, kernel: kernel).contains(tuiEffort) { tuiEffort = "" }
                refresh()
            }
            action.subtitle = choice.detail.nilIfEmpty
            return action
        })
        modelButton.isEnabled = !busy
        let levels = TuiModels.efforts(tuiModel, kernel: kernel)
        effortRow.isHidden = levels.isEmpty
        setChoice(effortButton, HarnessEffort.label(tuiEffort))
        effortButton.menu = effortMenu(levels, current: tuiEffort) { [weak self] level in self?.tuiEffort = level }
        effortButton.isEnabled = !busy
        permissionRow.isHidden = true
    }

    private func effortMenu(_ levels: [String], current: String, choose: @escaping (String) -> Void) -> UIMenu {
        UIMenu(options: .singleSelection, children: ([""] + levels).map { level in
            touchAction(.selection, title: HarnessEffort.label(level), state: level == current ? .on : .off) { [weak self] _ in
                choose(level)
                self?.refresh()
            }
        })
    }

    private func refreshDraft(_ busy: Bool) {
        let choose: (String, String) -> Void = { [weak self] id, value in self?.configure(["configId": id, "value": value]) }
        let model = options.first(where: \.isModel)
        modelRow.isHidden = false
        setChoice(modelButton, model?.currentName.nilIfEmpty ?? (busy ? "…" : "默认"),
                  image: ModelIcon.image(for: AcpOption.modelId(model?.current ?? "")))
        modelButton.menu = model.map { UIMenu(children: $0.menu(icons: true, choose: choose)) }
        modelButton.isEnabled = model != nil && !busy
        let effort = options.first(where: \.isEffort)
        effortRow.isHidden = effort == nil
        setChoice(effortButton, effort?.currentName ?? "")
        effortButton.menu = effort.map { UIMenu(options: .singleSelection, children: $0.menu(choose: choose)) }
        effortButton.isEnabled = !busy
        let permission = kernelSettingsMenu(kernel, options: options, settings: settings, from: self) { [weak self] input in
            self?.configure(input)
        }
        permissionRow.isHidden = permission.isEmpty
        let mode = options.first(where: \.isMode)
        let full = settings.flag("fullAccess") || mode?.current == AcpOption.fullAccess
        setChoice(permissionButton, full ? "完全访问" : mode?.currentName.nilIfEmpty ?? "默认",
                  image: icon(full ? "exclamationmark.shield" : "checkmark.shield"))
        permissionButton.menu = UIMenu(children: permission)
        permissionButton.isEnabled = !busy
    }

    private func setChoice(_ button: UIButton, _ title: String, image: UIImage? = nil) {
        var config = button.configuration ?? .gray()
        config.title = title
        config.image = fittedImage(image, 18)
        button.configuration = config
    }

    private func start() {
        guard !launched, loading == 0 else { return }
        if kernel == .coda {
            guard !codaModel.isEmpty else { return }
            let model = codaModel, effort = codaEffort
            loading += 1
            performTask { [weak self] in
                guard let self else { return }
                defer { loading -= 1 }
                let made = try await relay.call(RelayScope(vendor: "coda", directory: directory, sessionId: ""), .create)
                guard let id = made.text("sessionId").nilIfEmpty else { throw ServiceError("电脑未创建会话") }
                guard !launched, !closed, kernel == .coda else { return }
                HarnessMemory.save(["model": model, "effort": effort], .coda, relay.api, directory)
                let scope = RelayScope(vendor: "coda", directory: directory, sessionId: id)
                launch(CodingPage(relay, scope, title: made.text("title", "新对话"), kernel: .coda, model: model, effort: effort))
            }
            return
        }
        if kernel.isRemote {
            startRemote()
            return
        }
        guard let control else { return }
        var saved: [String: String] = [:]
        for option in options {
            if option.isModel { saved["model"] = option.current }
            if option.isEffort { saved["effort"] = option.current }
            if option.isMode, option.current != AcpOption.fullAccess { saved["mode"] = option.current }
        }
        HarnessMemory.save(saved, kernel, relay.api, directory)
        launch(CodingPage(relay, control.scope, title: snapshot.text("title", "新对话"), kernel: kernel,
                          control: control, snapshot: snapshot))
    }

    private func startRemote() {
        let item = kernel, host = hostId, path = cwd, model = tuiModel, effort = tuiEffort
        guard !host.isEmpty, path.hasPrefix("/") else { return }
        cwdField.resignFirstResponder()
        loading += 1
        performTask { [weak self] in
            guard let self else { return }
            defer { loading -= 1 }
            var input: Record = ["hostId": host, "cwd": path, "adapter": item.adapter]
            input["model"] = TuiModels.launchModel(model, kernel: item)
            input["effort"] = effort.nilIfEmpty
            let view = try await relay.call(RelayScope(vendor: "tui", directory: directory, sessionId: ""), .create, input)
            guard let id = view.text("sessionId").nilIfEmpty else { throw ServiceError("电脑未创建会话") }
            HarnessMemory.save(["model": model, "effort": effort], item, relay.api, directory)
            HarnessMemory.setPlace(host: host, cwd: path, relay.api, directory)
            let scope = RelayScope(vendor: "tui", directory: directory, sessionId: id)
            // 开终端途中关了窗口或换了内核：结束刚开的终端并删掉这个空会话，与没开始一样。
            guard !closed, !launched, kernel == item else {
                Task { [relay] in _ = try? await relay.call(scope, .remove) }
                return
            }
            launch(TuiPage(relay, scope, title: view.text("title", "新对话"), kernel: item, snapshot: view))
        }
    }

    private func launch(_ page: UIViewController) {
        launched = true
        control = nil
        HarnessMemory.setKernel(kernel, relay.api, directory)
        refresh()
        let started = started
        dismiss(animated: true) { started(page) }
    }
}

/// 接力会话（HD-D6、HD-D7）：打开即跟看，发送、答复或改设置时自动接管，电脑可随时收回。
private final class CodingPage: ConversationPage {
    override var compactSteps: Bool { true }
    let control: SessionControl
    let kernel: HarnessKernel
    private var connected = false
    private var limited = false
    private var writerBusy = false
    private var waiting = false
    private var configuring = false
    private var effort = ""
    private var options: [AcpOption] = []
    private var settings: Record = [:]
    private var connection = 0
    private var notice = ""
    private var pendingView: Record?
    private let heading = HeadingButton(type: .system)
    private var handBack: UIBarButtonItem!
    private var moreItem: UIBarButtonItem!
    private var input: HarnessInput!
    private var commands: [Record] = []
    private var plan: [Record] = []
    private var usage: Record = [:]
    private var agents: [Record] = []
    /// 正在改写的用户消息：发送时从这条起重来。`draft` 是改写前输入框里的草稿。
    private var rewriting: (entry: String, files: [Record], draft: String)?
    /// dsh 回合中发送的消息：与桌面队列相同，回合结束后按顺序发出；发送失败或手动停止时暂停。
    private var queue: [Queued] = [] { didSet { Self.queues[control.scope.sessionId] = queue.isEmpty ? nil : queue } }
    /// 离开对话页后仍保留未发出的消息，重新打开时先暂停，由用户决定是否继续。
    private static var queues: [String: [Queued]] = [:]
    private var queuePaused = false
    override var allowAppend: Bool { !waiting }
    override var hasInput: Bool { (super.hasInput || !(input?.isEmpty ?? true)) && !waiting }

    private struct Queued {
        let id = UUID()
        let text: String
        let files: [Attachment]
    }

    init(_ relay: HarnessRelay, _ scope: RelayScope, title: String, kernel: HarnessKernel,
         model: String = "", effort: String = "", control: SessionControl? = nil, snapshot: Record? = nil) {
        self.control = control ?? SessionControl(relay, scope)
        self.kernel = kernel
        let saved = kernel == .coda && effort.isEmpty ? HarnessMemory.choices(.coda, relay.api, scope.directory)["effort"] ?? "" : effort
        self.effort = saved
        pendingView = snapshot
        super.init(relay.api)
        self.title = title
        modelId = model
        if kernel != .coda { avatar = kernel.logoName }
        if let kept = Self.queues[scope.sessionId] {
            queue = kept
            queuePaused = true
        }
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        prepareHeading(heading, in: self) { [weak self] in
            guard let self, canWrite, !busy else { return [] }
            return try await modelActions()
        }
        handBack = UIBarButtonItem(title: "交还", primaryAction: touchAction(.stop) { [weak self] _ in self?.control.release() })
        moreItem = UIBarButtonItem(image: icon("ellipsis.circle"),
                                   menu: UIMenu(children: [ModelMenu.deferred { [weak self] in try await self?.moreActions() ?? [] }]))
        moreItem.accessibilityLabel = "更多"
        input = HarnessInput(page: self, directory: control.scope.directory)
        input.changed = { [weak self] in self?.updateActions() }
        input.relay = control.relay
        input.commands = { [weak self] in try await self?.commandList() ?? [] }
        input.panels = { [weak self] in
            [touchAction(title: "Git 变更", image: icon("arrow.triangle.branch")) { [weak self] _ in
                guard let self else { return }
                push(gitChangesPage(control.relay, directory: control.scope.directory))
            }, touchAction(title: "引用文件", image: icon("at")) { [weak self] _ in
                guard let self else { return }
                push(FilesPage(control.relay, directory: control.scope.directory) { [weak self] path in
                    guard let self else { return }
                    input.quote(path)
                    navigationController?.popToViewController(self, animated: true)
                })
            }]
        }
        input.install()
        canWrite = false
        control.changed = { [weak self] active, reason in
            guard let self else { return }
            notice = active ? "" : reason
            showControl()
        }
        showControl()
        if kernel == .coda {
            Task { [weak self] in
                guard let list = try? await self?.api.models(includeCustom: true), let self else { return }
                catalog = list
                fitEffort()
                showModel(modelId)
                refreshHeading()
            }
        }
        if let pendingView { apply(pendingView) }
        refreshHeading()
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
        connection += 1
        control.release()
        super.stopWatching()
    }
    override func resume() { if viewIfLoaded?.window != nil { beginWatch() } }

    private func beginWatch() {
        liveTask?.cancel()
        connection += 1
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
        connection += 1
        control.release(reason)
        notice = "连接中断"
        canWrite = false
        busy = false
        showControl()
        setStatus(reason)
    }

    /// 只读和断线写在标题上方；控制中只在右上角留「交还」。
    private func showControl() {
        guard isViewLoaded else { return }
        let items: [UIBarButtonItem] = control.active ? [moreItem, handBack] : [moreItem]
        heading.limit = headingLimit(in: self, icons: 1, handBack: control.active)
        navigationItem.rightBarButtonItems = items
        let text = limited ? (writerBusy ? "其他进程正在写入 · 只读" : "只读") : notice
        if navigationItem.prompt != text.nilIfEmpty { navigationItem.prompt = text.nilIfEmpty }
    }

    private func levels(_ model: String) -> [String] {
        HarnessEffort.levels(catalog.first { $0.modelId == model }?.reasoningLevels)
    }

    /// 目录还没取到时保留选择，取到后去掉当前模型不支持的档位。
    private func fitEffort() {
        guard !catalog.isEmpty, !effort.isEmpty, !levels(modelId).contains(effort) else { return }
        effort = ""
    }

    private func refreshHeading() {
        guard isViewLoaded else { return }
        var model = "", level = ""
        if kernel == .coda {
            model = modelId.isEmpty ? "" : modelName(modelId)
            level = effort.isEmpty ? "" : HarnessEffort.label(effort)
        } else {
            model = options.first(where: \.isModel)?.currentName ?? ""
            level = options.first(where: \.isEffort)?.currentName ?? ""
        }
        applyHeading(heading, title: title ?? "编程会话", subtitle: [kernel.name, model, level].filter { !$0.isEmpty }.joined(separator: " · "))
    }

    private func apply(_ view: Record) {
        guard view.text("sessionId") == control.scope.sessionId else { return }
        pendingView = nil
        let initial = !connected
        connected = true
        // 重连后的首个快照：断线提示作废。
        if initial, notice == "连接中断" { notice = "" }
        limited = view.flag("readOnly")
        writerBusy = view.flag("writerBusy")
        if limited { control.release() }
        canWrite = !limited
        showControl()
        title = view.text("title", title ?? "编程会话")
        busy = view.flag("running")
        lines = Line.history(view.rows("messages"))
        for card in view.rows("cards") where !lines.contains(where: { $0.id == card.text("callId") }) {
            lines.append(.prompt(card))
        }
        if !busy, let reason = view.text("error").nilIfEmpty {
            lines.append(Line(reason, role: "error", id: "turnError:\(lines.last?.id ?? "")"))
        }
        usage = view.object("contextUsage")
        let cards = lines.compactMap(\.question)
        if !view.rows("permissions").isEmpty || !view.rows("questions").isEmpty || cards.contains(where: { questionRestriction($0) == nil }) {
            setStatus("等待处理请求…", .asking)
        } else if let restricted = cards.first {
            showPending(restricted)
        } else if busy && lines.last?.role == "assistant" {
            setStatus("正在回复…", .writing)
        } else { setStatus(busy ? "正在执行…" : "", .running) }
        if kernel == .coda {
            if modelId.isEmpty {
                // 从列表打开：模型与强度以这个会话自己的选择为准。
                modelId = view.text("modelId")
                effort = view.text("thinkingLevel")
                fitEffort()
            }
            showModel(modelId)
        } else {
            options = view.rows("configOptions").map(AcpOption.init)
            if let next = view["settings"] as? Record { settings = next }
            let model = options.first(where: \.isModel)
            modelButton.isHidden = options.isEmpty && settings.isEmpty
            showModel(AcpOption.modelId(model?.current ?? ""), title: model?.currentName.nilIfEmpty ?? "会话设置",
                      symbol: model == nil ? "slider.horizontal.3" : nil)
        }
        for p in view.rows("permissions") {
            let args = p.object("args")
            let description = args.keys.sorted().map { key in key + "  " + String(describing: args[key] ?? "") }.joined(separator: "\n")
            var q = p
            q["callId"] = p["requestId"]
            q["permission"] = true
            q["question"] = [p.flag("tainted") ? "这个会话读过远端内容，请核对后再允许。" : "", p.text("toolName"), description]
                .filter { !$0.isEmpty }.joined(separator: "\n")
            lines.append(.prompt(q))
        }
        for item in view.rows("questions") {
            var q = item
            q["callId"] = item["requestId"]
            lines.append(.prompt(q))
        }
        commands = view.rows("commands")
        plan = view.rows("plan")
        agents = view.rows("subAgents")
        input.attachable = !(kernel == .coda && busy)
        showDock()
        refreshHeading()
        render(initial)
        drain()
    }

    /// 「⋯」（HD-D10）：重命名（Coda、Codex）、分叉（内核声明支持时），以及 Codex 的审查、压缩与会话目标。
    private func moreActions() async throws -> [UIMenuElement] {
        let none: [UIMenuElement] = [UIAction(title: limited ? "只读会话" : "没有可用操作", attributes: .disabled) { _ in }]
        guard canWrite else { return none }
        var items: [UIMenuElement] = []
        let relay = control.relay, scope = control.scope
        let used = usage.number("used"), size = usage.number("size")
        if used > 0, size > 0 {
            let detail = "\(used.formatted(.number.notation(.compactName))) / \(size.formatted(.number.notation(.compactName)))"
            items.append(UIAction(title: "上下文 \(min(100, used * 100 / size))%", subtitle: detail, image: icon("gauge.with.dots.needle.33percent"),
                                  attributes: .disabled) { _ in })
        }
        if kernel == .coda || kernel == .codex {
            items.append(touchAction(title: "重命名", image: icon("pencil")) { [weak self] _ in self?.rename() })
        }
        if kernel == .coda {
            if let mode = try? await CodaPermission.load(relay, scope.directory) {
                items.append(UIMenu(title: "权限模式", subtitle: CodaPermission.label(mode), image: icon("checkmark.shield"), children: [
                    UIMenu(title: "所有 Coda 会话共用", options: .displayInline,
                           children: CodaPermission.choices(mode, relay, scope.directory, from: self) { _ in })
                ]))
            }
            if !agents.isEmpty {
                items.append(UIMenu(title: "子代理", image: icon("person.2"), children: agents.map { child in
                    let action = touchAction(title: child.text("name", "子代理")) { [weak self] _ in
                        var target = scope
                        target.sessionId = child.text("file")
                        self?.push(CodingPage(relay, target, title: child.text("name", "子代理"), kernel: .coda))
                    }
                    action.subtitle = ["running": "进行中", "completed": "已完成", "error": "失败", "limited": "达到上限",
                                       "cancelled": "已中断", "inputRequired": "等待回答"][child.text("status")]
                    return action
                }))
            }
        }
        if kernel != .coda {
            let kernels = (try? await control.relay.call(.global, .kernels).rows("kernels")) ?? []
            if kernels.first(where: { $0.text("vendor") == kernel.rawValue })?.flag("fork") == true {
                items.append(touchAction(title: "分叉会话", image: icon("arrow.triangle.branch")) { [weak self] _ in self?.fork() })
            }
            if kernels.first(where: { $0.text("vendor") == kernel.rawValue })?.flag("quota") == true {
                items.append(touchAction(title: "账号额度", image: icon("chart.bar")) { [weak self] _ in
                    guard let self else { return }
                    push(QuotaPage(relay, scope, name: kernel.name))
                })
            }
        }
        guard kernel == .codex, !busy else { return items.isEmpty ? none : items }
        items.append(UIMenu(title: "代码审查", image: icon("checklist"), children: [
            touchAction(title: "未提交的变更") { [weak self] _ in
                self?.codex(["action": "review", "target": ["type": "uncommittedChanges"]])
            },
            touchAction(title: "与分支对比…") { [weak self] _ in
                self?.ask("与分支对比", placeholder: "分支名，如 main") { ["action": "review", "target": ["type": "baseBranch", "branch": $0]] }
            },
            touchAction(title: "指定提交…") { [weak self] _ in
                self?.ask("审查提交", placeholder: "提交 SHA") { ["action": "review", "target": ["type": "commit", "sha": $0]] }
            },
            touchAction(title: "自定义说明…") { [weak self] _ in
                self?.ask("自定义审查", placeholder: "审查要求") { ["action": "review", "target": ["type": "custom", "instructions": $0]] }
            }
        ]))
        items.append(touchAction(title: "压缩上下文", image: icon("arrow.down.right.and.arrow.up.left")) { [weak self] _ in
            self?.codex(["action": "compact"])
        })
        items.append(UIMenu(title: "会话目标", image: icon("target"), children: [
            touchAction(title: "查看目标") { [weak self] _ in self?.codex(["action": "goal"]) },
            touchAction(title: "设定目标…") { [weak self] _ in
                self?.ask("设定目标", placeholder: "目标说明") { ["action": "setGoal", "objective": $0] }
            },
            touchAction(title: "暂停") { [weak self] _ in self?.codex(["action": "changeGoal", "status": "paused"]) },
            touchAction(title: "继续") { [weak self] _ in self?.codex(["action": "changeGoal", "status": "active"]) },
            touchAction(title: "标为完成") { [weak self] _ in self?.codex(["action": "changeGoal", "status": "complete"]) },
            touchAction(title: "清除目标", attributes: .destructive) { [weak self] _ in self?.codex(["action": "clearGoal"]) }
        ]))
        return items
    }

    private func ask(_ title: String, placeholder: String, body: @escaping (String) -> Record) {
        let alert = UIAlertController(title: title, message: nil, preferredStyle: .alert)
        alert.addTextField { $0.placeholder = placeholder }
        alert.addAction(dialogAction(title: "取消", style: .cancel))
        alert.addAction(dialogAction(title: "确定", style: .default) { [weak self, weak alert] _ in
            guard let value = alert?.textFields?.first?.text?.trimmed, !value.isEmpty else { return }
            self?.codex(body(value))
        })
        present(alert, animated: true)
    }

    /// Codex 原生操作按真人在桌面上的操作处理，需要接管控制。审查与压缩会开一轮，进度随事件流显示；目标操作弹出当前目标。
    private func codex(_ body: Record) {
        let context = conversationContext
        let action = body.text("action")
        performTask { [weak self] in
            guard let self else { return }
            let result = try await control.send(.codex, body)
            guard context == conversationContext, action.lowercased().contains("goal") else { return }
            let goal = result.object("goal")
            let status = ["active": "进行中", "paused": "已暂停", "blocked": "受阻", "complete": "已完成",
                          "usageLimited": "达到用量上限", "budgetLimited": "达到目标预算"][goal.text("status")] ?? goal.text("status")
            let message = goal.isEmpty ? "当前没有会话目标" : [goal.text("objective"), status].filter { !$0.isEmpty }.joined(separator: "\n\n")
            let alert = UIAlertController(title: "会话目标", message: message, preferredStyle: .alert)
            alert.addAction(dialogAction(title: "好", style: .cancel))
            present(alert, animated: true)
        }
    }

    private func rename() {
        let alert = UIAlertController(title: "重命名", message: nil, preferredStyle: .alert)
        alert.addTextField { [weak self] field in
            field.text = self?.title
            field.clearButtonMode = .whileEditing
        }
        alert.addAction(dialogAction(title: "取消", style: .cancel))
        alert.addAction(dialogAction(title: "保存", style: .default) { [weak self, weak alert] _ in
            guard let self, let name = alert?.textFields?.first?.text?.trimmed, !name.isEmpty else { return }
            let value = String(name.prefix(80))
            performTask { [weak self] in
                guard let self else { return }
                _ = try await control.relay.call(control.scope, .rename, ["name": value])
                title = value
                refreshHeading()
            }
        })
        present(alert, animated: true)
    }

    /// Coda 会话的消息操作，规则与桌面相同：用户消息可改写、重发、回退，回复可分叉。回复进行中不提供。
    override func messageActions(for line: Line) -> [UIMenuElement] {
        guard kernel == .coda, canWrite, !busy, !waiting else { return [] }
        if let reply = line.answers {
            return [touchAction(title: "从这里分叉", image: icon("arrow.triangle.branch")) { [weak self] _ in self?.fork(["replyTo": reply]) }]
        }
        guard case .entry(let entry)? = line.removal, line.role == "user" || line.mine else { return [] }
        let text = lines.first { $0.role == "user" && $0.removal == line.removal }?.text ?? ""
        let files = lines.filter { $0.mine && $0.removal == line.removal }.compactMap(\.file).map { file in
            file.filter { ["name", "path", "mimeType"].contains($0.key) }
        }
        return [
            touchAction(title: "改写", image: icon("pencil")) { [weak self] _ in
                guard let self else { return }
                rewriting = (entry, files, rewriting?.draft ?? field.text ?? "")
                field.text = text
                textViewDidChange(field)
                showDock()
                field.becomeFirstResponder()
            },
            touchAction(title: "重新发送", image: icon("arrow.clockwise")) { [weak self] _ in
                self?.confirm("重新发送？", "这条消息之后的对话记录会移除，已修改的文件不会撤销。", button: "重新发送") {
                    self?.resend(entry, text, files)
                }
            },
            touchAction(title: "回退到这条之前", image: icon("arrow.uturn.backward"), attributes: .destructive) { [weak self] _ in
                self?.confirm("回退对话？", "回退将移除这条消息以及之后的全部对话记录，不会撤销工作区里已经修改的文件。", button: "回退", destructive: true) {
                    self?.rewind(entry)
                }
            }
        ]
    }

    private func resend(_ entry: String, _ text: String, _ files: [Record]) {
        guard canWrite, !busy, !waiting else { return }
        if modelId.isEmpty { pickModel(); return }
        deliver(Queued(text: text, files: []), from: (entry, files))
    }

    private func rewind(_ entry: String) {
        guard canWrite, !busy, !waiting else { return }
        waiting = true
        updateActions()
        performTask { [weak self] in
            guard let self else { return }
            defer { waiting = false; updateActions() }
            let view = try await control.send(.rewind, ["entryId": entry])
            if rewriting != nil { cancelEdit() }
            apply(view)
        }
    }

    private func cancelEdit() {
        guard let draft = rewriting?.draft else { return }
        rewriting = nil
        field.text = draft
        textViewDidChange(field)
        showDock()
    }

    /// 分叉出的新会话在同一工程、同一内核里打开。
    private func fork(_ from: Record = [:]) {
        performTask { [weak self] in
            guard let self else { return }
            let made = try await control.relay.call(control.scope, .fork, from)
            guard let id = made.text("sessionId").nilIfEmpty else { throw ServiceError("电脑未创建会话") }
            var scope = control.scope
            scope.sessionId = id
            push(CodingPage(control.relay, scope, title: made.text("title", "分叉会话"), kernel: kernel))
        }
    }

    /// 命令与技能：Coda 列工作区与全局技能（`/skill:名称`），ACP 列内核通告的命令（Codex 技能用 `$名称`）。
    private func commandList() async throws -> [HarnessInput.Command] {
        if kernel == .coda {
            let skills = try await control.relay.call(control.scope, .commands).rows("skills")
            return skills.map { .init(insert: "/skill:\($0.text("name")) ", title: $0.text("name"), detail: $0.text("description")) }
        }
        let prefix = kernel == .codex ? "$" : "/"
        return commands.map { item in
            let name = item.text("name").trimmingCharacters(in: CharacterSet(charactersIn: "/$"))
            return .init(insert: prefix + name + " ", title: prefix + name, detail: item.text("description"))
        }
    }

    private func showDock() {
        var rows = [HarnessInput.planRow(plan)].compactMap { $0 }
        if !queue.isEmpty {
            var items = queue.map { item -> UIMenuElement in
                let title = item.text.trimmed.nilIfEmpty ?? "\(item.files.count) 个附件"
                return UIMenu(title: title, children: [
                    touchAction(.stop, title: "移出排队", image: icon("trash"), attributes: .destructive) { [weak self] _ in
                        self?.queue.removeAll { $0.id == item.id }
                        self?.showDock()
                    }
                ])
            }
            if queuePaused {
                items.insert(touchAction(title: "继续发送", image: icon("play")) { [weak self] _ in
                    self?.queuePaused = false
                    self?.showDock()
                    self?.drain()
                }, at: 0)
            }
            rows.append(.init(symbol: queuePaused ? "pause.circle" : "clock",
                              title: "排队 \(queue.count) 条" + (queuePaused ? " · 已暂停" : " · 回合结束后发送"), menu: items))
        }
        if rewriting != nil {
            rows.insert(.init(symbol: "pencil", title: "改写消息，之后的对话会移除", menu: [
                touchAction(.stop, title: "取消改写", image: icon("xmark")) { [weak self] _ in self?.cancelEdit() }
            ]), at: 0)
        }
        input.showDock(rows)
    }

    private func drain() {
        guard kernel == .dsh, !busy, !waiting, canWrite, !queuePaused, !queue.isEmpty else { return }
        deliver(queue.removeFirst())
    }

    override var conversationContext: String { "\(connection)" }

    override func updateActions() {
        super.updateActions()
        if configuring { modelButton.isEnabled = false }
        input?.setEnabled(canWrite && !waiting)
    }

    /// 模型按钮与标题菜单共用：Coda 每轮带模型与强度，外部内核改的是会话配置。
    override func modelActions() async throws -> [UIMenuElement] {
        let context = conversationContext
        guard kernel == .coda else { return acpActions() }
        let models = try await api.models(includeCustom: true)
        guard context == conversationContext, canWrite, !busy else { return [] }
        guard !models.isEmpty else { throw ServiceError("电脑账号没有可用模型") }
        catalog = models
        var menu: [UIMenuElement] = []
        let steps = levels(modelId)
        if !steps.isEmpty {
            let current = effort
            menu.append(UIMenu(options: .displayInline, children: [
                UIMenu(title: "思考强度", subtitle: HarnessEffort.label(current), image: icon("brain"), options: .singleSelection,
                       children: ([""] + steps).map { level in
                           touchAction(.selection, title: HarnessEffort.label(level), state: level == current ? .on : .off) { [weak self] _ in
                               guard let self, context == conversationContext else { return }
                               effort = level
                               refreshHeading()
                           }
                       })
            ]))
        }
        menu += ModelMenu.choices(models, selected: modelId) { [weak self] id in
            guard let self, context == conversationContext, canWrite, !busy else { return }
            modelId = id
            fitEffort()
            showModel(id)
            refreshHeading()
        }
        return menu
    }

    private func acpActions() -> [UIMenuElement] {
        let choose: (String, String) -> Void = { [weak self] id, value in self?.configure(["configId": id, "value": value]) }
        var menu: [UIMenuElement] = []
        if let effort = options.first(where: \.isEffort) {
            menu.append(UIMenu(title: effort.name.nilIfEmpty ?? "思考强度", subtitle: effort.currentName.nilIfEmpty, image: icon("brain"),
                               options: .singleSelection, children: effort.menu(choose: choose)))
        }
        menu += kernelSettingsMenu(kernel, options: options, settings: settings, from: self) { [weak self] input in
            self?.configure(input)
        }
        var result: [UIMenuElement] = menu.isEmpty ? [] : [UIMenu(options: .displayInline, children: menu)]
        if let model = options.first(where: \.isModel) {
            result.append(UIMenu(options: .displayInline, children: model.menu(icons: true, choose: choose)))
        }
        return result
    }

    private func configure(_ input: Record) {
        let context = conversationContext
        guard canWrite, !busy, !configuring else { return }
        configuring = true
        updateActions()
        performTask { [weak self] in
            guard let self else { return }
            defer { configuring = false; updateActions() }
            let view = try await control.send(.config, input)
            if context == conversationContext { apply(view) }
        }
    }

    override func submit() {
        guard canWrite, !waiting, hasInput, !input.importing else { return }
        if kernel == .coda && !busy && modelId.isEmpty { pickModel(); return }
        TouchFeedback.play(.press)
        let item = Queued(text: field.text ?? "", files: input.files)
        if kernel == .dsh && (busy || !queue.isEmpty) {
            // dsh 不支持回合中追加输入：与桌面一样先排队。
            queue.append(item)
            field.text = ""
            textViewDidChange(field)
            input.clear(item.files)
            showDock()
            drain()
            return
        }
        // 改写期间会话又开始运行（如电脑上发了消息）时，等它结束再发。
        if rewriting != nil, busy { showError(ServiceError("对话正在进行中，结束后再发送改写")); return }
        deliver(item, draft: true, from: rewriting.map { ($0.entry, $0.files) })
    }

    /// 发送一条消息：附件先写进工程，再交给内核。`draft` 表示来自输入框，成功后清空对应的草稿；
    /// 来自排队的发送失败时放回队首并暂停。
    /// `from` 是改写或重发的用户消息：从它起重来，原有附件一并带上。
    private func deliver(_ item: Queued, draft: Bool = false, from: (entry: String, files: [Record])? = nil) {
        waiting = true
        updateActions()
        showDock()
        performTask { [self] in
            defer { waiting = false; updateActions() }
            do {
                var body: Record = ["text": item.text]
                let attachments = (from?.files ?? []) + (try await input.upload(item.files))
                body["resendFrom"] = from?.entry
                if !attachments.isEmpty { body["attachments"] = attachments }
                if kernel == .coda {
                    body["modelId"] = modelId
                    fitEffort()
                    if !effort.isEmpty { body["thinkingLevel"] = effort }
                }
                try await control.send(.prompt, body)
            } catch {
                if !draft, from == nil {
                    queue.insert(item, at: 0)
                    queuePaused = true
                    showDock()
                }
                throw error
            }
            if draft {
                if from != nil {
                    // 改写已送达，还回改写前的草稿。
                    let kept = rewriting?.draft ?? ""
                    rewriting = nil
                    if field.text == item.text { field.text = kept; textViewDidChange(field) }
                    showDock()
                } else if field.text == item.text { field.text = ""; textViewDidChange(field) }
                input.clear(item.files)
            }
            apply(try await control.relay.call(control.scope, .snapshot))
        }
    }

    override func stopTurn() {
        if !queue.isEmpty {
            queuePaused = true
            showDock()
        }
        performTask { [control] in try await control.send(.cancel) }
    }

    /// 授权卡给出内核的全部选项（含始终允许），与电脑上一致（HD-D11）。
    override func askQuestion(_ q: Record, reply: @escaping (Record) -> Void) {
        guard kernel != .coda else { super.askQuestion(q, reply: reply); return }
        if q.flag("permission") {
            let choices = q.rows("options").filter { !$0.text("optionId").isEmpty }
            let alert = UIAlertController(title: q.text("title", "需要授权"), message: q.text("question"), preferredStyle: .alert)
            if let diff = q.text("diff").nilIfEmpty {
                alert.addAction(dialogAction(title: "查看改动", style: .default) { [weak self] _ in
                    self?.push(TextPage("改动", text: diff, code: true, diff: true))
                })
            }
            for choice in choices {
                let reject = choice.text("kind").hasPrefix("reject")
                let name = choice.text("name", reject ? "拒绝" : "允许")
                alert.addAction(dialogAction(title: name, style: reject ? .destructive : .default) { _ in
                    reply(["optionId": choice.text("optionId")])
                })
            }
            if !choices.contains(where: { $0.text("kind").hasPrefix("reject") }) {
                alert.addAction(dialogAction(title: "拒绝请求", style: .destructive) { _ in reply(["cancelled": true]) })
            }
            alert.addAction(dialogAction(title: "稍后", style: .cancel))
            present(alert, animated: true)
        } else {
            let fields = ElicitField.parse(q.object("schema"))
            if !fields.isEmpty {
                sheet(ElicitPage("\(kernel.name) 提问", message: q.text("message"), fields: fields, reply: reply), medium: true)
                return
            }
            let alert = UIAlertController(title: q.text("message", "\(kernel.name) 提问"), message: "请在电脑上回答，或跳过", preferredStyle: .alert)
            alert.addAction(dialogAction(title: "跳过", style: .destructive) { _ in reply(["action": "decline"]) })
            alert.addAction(dialogAction(title: "稍后", style: .cancel))
            present(alert, animated: true)
        }
    }

    override func toolDetail(_ id: String) async throws -> Record {
        try await control.relay.call(control.scope, .detail, ["id": id])
    }

    /// 对话里的文件链接与附件：由电脑读取工程内的文件后预览。
    override func openFile(_ file: Record) {
        let path = file.text("path")
        guard !path.isEmpty else { return }
        performTask { [weak self] in
            guard let self else { return }
            let data = try await control.relay.call(control.scope, .file, ["path": path]).text("data")
            guard let bytes = Data(base64Encoded: data) else { throw ServiceError("无法读取这个文件") }
            let page = try await Preview.make(bytes, name: file.text("name", (path as NSString).lastPathComponent))
            guard viewIfLoaded?.window != nil, presentedViewController == nil else { return }
            present(page, animated: true)
        }
    }

    override func answer(_ q: Record, _ input: Record) async throws {
        var response = input
        let key = kernel == .coda ? "callId" : "requestId"
        response[key] = q[key]
        try await control.send(kernel == .coda || q.flag("permission") ? .answer : .elicit, response)
    }
}
