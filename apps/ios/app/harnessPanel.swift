import UIKit

/// 远程终端里的面板（`/config`、`/mcp`、`/usage`，多选与多页提问等）：画面随终端实时刷新，按键与打字写回终端。
final class TuiPanelPage: UIViewController, UITextFieldDelegate {
    private var dialog: Record
    private let send: (Record) async throws -> Void
    private let openTerminal: () -> Void
    private let screen = UITextView()
    private let options = UIStackView()
    private let hints = UIStackView()
    private let field = UITextField()
    private lazy var screenHeight = screen.heightAnchor.constraint(equalToConstant: 80)
    private var sending = false

    init(_ dialog: Record, send: @escaping (Record) async throws -> Void, openTerminal: @escaping () -> Void) {
        self.dialog = dialog
        self.send = send
        self.openTerminal = openTerminal
        super.init(nibName: nil, bundle: nil)
        title = "终端面板"
    }
    required init?(coder: NSCoder) { nil }

    /// 画面文字：手机较窄，对齐用的长空格收成两个。
    static func text(_ dialog: Record, limit: Int? = nil) -> String {
        guard let rows = dialog["screen"] as? [String], !rows.isEmpty else { return dialog.text("title") }
        var lines: [String] = []
        for row in rows {
            let lead = row.prefix { $0 == " " }
            // 只有图形的行（用量动画等）在手机上折行后不可读
            if row.unicodeScalars.contains(where: { (0x2800...0x28FF).contains($0.value) }) { continue }
            let line = String(lead) + String(row.dropFirst(lead.count)).replacingOccurrences(of: #" {3,}"#, with: "  ", options: .regularExpression)
            if line.trimmed.isEmpty, lines.last?.trimmed.isEmpty ?? true { continue }
            lines.append(line.trimmed.isEmpty ? "" : line)
        }
        if let limit, lines.count > limit { lines = Array(lines.prefix(limit)) + ["…"] }
        return lines.joined(separator: "\n")
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        navigationItem.leftBarButtonItem = UIBarButtonItem(title: "返回", primaryAction: touchAction(.stop) { [weak self] _ in self?.press("Escape") })
        navigationItem.rightBarButtonItems = [
            UIBarButtonItem(title: "收起", primaryAction: touchAction { [weak self] _ in self?.dismiss(animated: true) }),
            buttonItem("terminal", "打开终端") { [weak self] in
                self?.dismiss(animated: true) { self?.openTerminal() }
            }
        ]
        screen.isEditable = false
        screen.alwaysBounceVertical = true
        screen.font = UIFontMetrics(forTextStyle: .footnote).scaledFont(for: .monospacedSystemFont(ofSize: 12, weight: .regular))
        screen.adjustsFontForContentSizeCategory = true
        screen.textContainerInset = UIEdgeInsets(top: 12, left: 12, bottom: 12, right: 12)
        screen.backgroundColor = .secondarySystemBackground
        screen.layer.cornerRadius = 16
        for stack in [options, hints] {
            stack.axis = .vertical
            stack.spacing = 8
        }
        field.borderStyle = .roundedRect
        field.placeholder = "输入文字，写到面板当前位置"
        field.autocorrectionType = .no
        field.autocapitalizationType = .none
        field.returnKeyType = .send
        field.delegate = self
        // 画面短时按内容收紧，选项紧跟在题目下面，空出来的地方留在按键区上方
        let filler = UIView()
        filler.setContentHuggingPriority(.init(1), for: .vertical)
        filler.setContentCompressionResistancePriority(.init(1), for: .vertical)
        screenHeight.priority = .defaultHigh
        let arrows = row([("Left", "arrow.left", "左"), ("Up", "arrow.up", "上"), ("Down", "arrow.down", "下"), ("Right", "arrow.right", "右")])
        let keys = row([("Tab", "arrow.right.to.line", "Tab"), ("Space", "space", "空格"), ("Backspace", "delete.left", "退格"), ("Enter", "return", "回车")])
        let stack = UIStackView(arrangedSubviews: [screen, options, hints, filler, field, arrows, keys])
        stack.axis = .vertical
        stack.spacing = 10
        stack.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 8),
            stack.leadingAnchor.constraint(equalTo: view.layoutMarginsGuide.leadingAnchor),
            stack.trailingAnchor.constraint(equalTo: view.layoutMarginsGuide.trailingAnchor),
            stack.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor, constant: -10),
            screen.heightAnchor.constraint(greaterThanOrEqualToConstant: 44),
            screenHeight
        ])
        refresh()
    }

    func update(_ next: Record) {
        dialog = next
        if isViewLoaded { refresh() }
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        let height = screen.sizeThatFits(CGSize(width: screen.bounds.width, height: .greatestFiniteMagnitude)).height.rounded(.up)
        if screen.bounds.width > 0, abs(screenHeight.constant - height) > 1 { screenHeight.constant = height }
        // 内容放得下就回到顶端；首次排版时宽度为 0，算出的滚动位置不可用
        if !screen.isDragging, !screen.isDecelerating, height <= screen.bounds.height + 1 { screen.contentOffset.y = -screen.adjustedContentInset.top }
    }

    private func refresh() {
        let text = Self.text(dialog)
        if screen.text != text {
            let offset = screen.contentOffset
            screen.text = text
            view.setNeedsLayout()
            screen.layoutIfNeeded()
            screen.contentOffset.y = min(offset.y, max(-screen.adjustedContentInset.top, screen.contentSize.height - screen.bounds.height))
        }
        options.arrangedSubviews.forEach { $0.removeFromSuperview() }
        let details = (dialog["details"] as? [String]) ?? []
        for (index, name) in ((dialog["options"] as? [String]) ?? []).enumerated() {
            var config = UIButton.Configuration.gray()
            config.title = name
            config.subtitle = details.indices.contains(index) ? details[index].nilIfEmpty : nil
            config.titleAlignment = .leading
            config.cornerStyle = .large
            let button = UIButton(configuration: config, primaryAction: touchAction(.selection) { [weak self] _ in self?.answer(["option": index]) })
            button.contentHorizontalAlignment = .leading
            options.addArrangedSubview(button)
        }
        options.isHidden = options.arrangedSubviews.isEmpty
        hints.arrangedSubviews.forEach { $0.removeFromSuperview() }
        // 固定按键区已有的键不重复列；其余按页脚写明的作用显示
        let extra = dialog.rows("hints").filter { !["Escape", "Enter", "Tab", "Space"].contains($0.text("key")) }
        var line: UIStackView?
        for (index, hint) in extra.enumerated() {
            if index % 3 == 0 {
                let next = UIStackView()
                next.spacing = 8
                next.distribution = .fillEqually
                hints.addArrangedSubview(next)
                line = next
            }
            let key = hint.text("key")
            var config = UIButton.Configuration.gray()
            config.title = key == "Right" ? "下一题" : "\(key) \(hint.text("label"))"
            config.titleLineBreakMode = .byTruncatingTail
            line?.addArrangedSubview(UIButton(configuration: config, primaryAction: touchAction { [weak self] _ in self?.press(key) }))
        }
        hints.isHidden = extra.isEmpty
    }

    private func row(_ keys: [(key: String, symbol: String, label: String)]) -> UIStackView {
        let stack = UIStackView(arrangedSubviews: keys.map { item in
            var config = UIButton.Configuration.gray()
            config.image = icon(item.symbol)
            config.cornerStyle = .large
            let button = UIButton(configuration: config, primaryAction: touchAction { [weak self] _ in self?.press(item.key) })
            button.accessibilityLabel = item.label
            button.heightAnchor.constraint(equalToConstant: 44).isActive = true
            return button
        })
        stack.spacing = 8
        stack.distribution = .fillEqually
        return stack
    }

    private func press(_ key: String) { answer(["key": key]) }

    private func answer(_ input: Record, done: @escaping () -> Void = {}) {
        guard !sending else { return }
        sending = true
        var body = input
        body["fingerprint"] = dialog.text("fingerprint")
        performTask { [weak self] in
            guard let self else { return }
            defer { sending = false }
            try await send(body)
            done()
        }
    }

    func textFieldShouldReturn(_ textField: UITextField) -> Bool {
        guard let text = field.text, !text.isEmpty else { press("Enter"); return false }
        answer(["text": text]) { [weak self] in self?.field.text = "" }
        return false
    }
}

/// 远程 CLI 常用的斜杠命令，与各 CLI 自带的清单一致；没列出的照样可以直接输入。
enum TuiCommands {
    private static let claude = [
        ("/compact", "压缩上下文"), ("/clear", "清空上下文，开始新会话"), ("/rewind", "回退对话与改动"), ("/resume", "切换到其他会话"),
        ("/context", "查看上下文占用"), ("/tasks", "查看与结束后台任务"), ("/usage", "用量与费用"), ("/mcp", "MCP 服务器"),
        ("/permissions", "工具权限规则"), ("/memory", "编辑记忆文件"), ("/skills", "技能"), ("/hooks", "查看钩子"),
        ("/config", "设置"), ("/status", "版本、账号与连接状态"), ("/init", "生成 CLAUDE.md"), ("/review", "审查改动"), ("/help", "帮助")
    ]
    private static let codex = [
        ("/compact", "压缩上下文"), ("/new", "开始新会话"), ("/resume", "切换到其他会话"), ("/model", "模型与思考强度"),
        ("/permissions", "权限"), ("/review", "审查改动"), ("/diff", "查看改动"), ("/mcp", "MCP 服务器"), ("/status", "会话状态与用量"), ("/init", "生成 AGENTS.md")
    ]
    // 只列核对过的，其余在 `/help` 里看
    private static let agy = [
        ("/clear", "清空上下文，开始新会话"), ("/resume", "切换到其他会话"), ("/usage", "用量"), ("/help", "帮助与全部命令")
    ]

    static func list(_ kernel: HarnessKernel) -> [HarnessInput.Command] {
        let rows = kernel == .claudeCode ? claude : kernel == .tuiCodex ? codex : agy
        return rows.map { HarnessInput.Command(insert: $0.0, title: $0.0, detail: $0.1) }
            + (kernel == .claudeCode ? [HarnessInput.Command(insert: "!", title: "!", detail: "直接在远端目录执行命令")] : [])
    }
}
