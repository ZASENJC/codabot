import UIKit

struct Line {
    enum Removal: Equatable {
        case entry(String)
        case reply(String)
    }
    var removal: Removal?
    var kernel: String?
    var id: String
    var role: String
    var name: String
    var text: String
    var note: String
    var question: Record?
    var file: Record?
    var reference: String?
    var avatar: String?

    init(_ text: String, role: String = "assistant", name: String = "", id: String = UUID().uuidString,
         note: String = "", question: Record? = nil, file: Record? = nil, reference: String? = nil, avatar: String? = nil) {
        self.text = text
        self.role = role
        self.name = name
        self.id = id
        self.note = note
        self.question = question
        self.file = file
        self.reference = reference
        self.avatar = avatar
    }

    static func history(_ messages: [Record], portraits: [String: String] = [:]) -> [Line] {
        messages.flatMap { message -> [Line] in
            let group = message.object("groupMessage")
            let speaker = message.object("memberSpeaker")
            let reply = group.object("replyTo")
            let role = message.text("role", "assistant")
            var text = message.text("content", message.text("text"))
            let parts = message.rows("parts")
            if text.isEmpty {
                text = (parts + message.rows("content")).filter { $0.text("type") == "text" }
                    .map { $0.text("content", $0.text("text")) }.joined(separator: "\n")
            }
            var result: [Line] = []
            let id = message.text("entryId", message.text("id", UUID().uuidString))
            if !text.isEmpty {
                let kernelName = ["codex": "Codex", "codexCoda": "Codex · Coda 模型", "agy": "Antigravity"][message.text("kernel")]
                result.append(Line(text, role: role, name: speaker.text("name", message.text("name", kernelName ?? "")),
                                   id: id, note: reply.text("preview", reply.text("text")),
                                   reference: reply.text("id").nilIfEmpty,
                                   avatar: portraits[speaker.text("file")] ?? speaker.text("avatar").nilIfEmpty))
                result[result.count - 1].kernel = message.text("kernel").nilIfEmpty
            }
            for part in parts where part.text("type") == "tool" {
                let tool = part.object("tool")
                let q = tool.object("question")
                if !q.isEmpty && !q.flag("answered") && tool.text("status") == "running" {
                    result.append(.prompt(q))
                } else if !tool.text("name").isEmpty {
                    result.append(Line(tool.text("title", tool.text("name")), role: "tool", note: tool.text("status")))
                }
            }
            for (index, file) in message.rows("attachments").enumerated() {
                result.append(Line(file.text("name", "附件"), role: "file", id: "\(id):file:\(index)", file: file))
            }
            if let error = message.text("error").nilIfEmpty { result.append(Line(error, role: "error")) }
            if let entry = message.text("entryId").nilIfEmpty, ["user", "assistant"].contains(role),
               message["report"] == nil, !message.flag("statusReply") {
                var target = Removal.entry(entry)
                if role == "assistant", group.isEmpty, let reply = message.text("replyTo").nilIfEmpty {
                    target = .reply(reply)
                }
                for i in result.indices where !["question", "tool"].contains(result[i].role) {
                    result[i].removal = target
                }
            }
            return result
        }
    }

    static func prompt(_ q: Record) -> Line {
        let title = q.text("title", q.flag("permission") ? "需要授权" : "需要回答")
        let note = q.text("memberName")
        return Line(q.text("question", q.text("message", title)), role: "question", name: title,
                    id: q.text("callId", UUID().uuidString), note: note, question: q)
    }
}

extension String {
    func renderedMarkdown(font: UIFont) -> NSAttributedString {
        let result = NSMutableAttributedString()
        let components = self.components(separatedBy: String(repeating: "\u{60}", count: 3))
        let attrs: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: UIColor.label]
        for (index, part) in components.enumerated() {
            if !index.isMultiple(of: 2) {
                let code = part.split(separator: "\n", maxSplits: 1, omittingEmptySubsequences: false)
                let content = code.count > 1 && code[0].count < 30 ? String(code[1]) : part
                result.append(NSAttributedString(string: content, attributes: [
                    .font: UIFont.monospacedSystemFont(ofSize: font.pointSize * 0.87, weight: .regular),
                    .foregroundColor: UIColor.label, .backgroundColor: UIColor.secondarySystemFill
                ]))
            } else if let parsed = try? AttributedString(markdown: part, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)) {
                let text = NSMutableAttributedString(attributedString: NSAttributedString(parsed))
                let all = NSRange(location: 0, length: text.length)
                text.addAttributes(attrs, range: all)
                text.enumerateAttribute(.inlinePresentationIntent, in: all) { value, range, _ in
                    guard let value = value as? NSNumber else { return }
                    let intent = InlinePresentationIntent(rawValue: value.uintValue)
                    if intent.contains(.code) {
                        text.addAttribute(.font, value: UIFont.monospacedSystemFont(ofSize: font.pointSize * 0.9, weight: .regular), range: range)
                    } else if intent.contains(.stronglyEmphasized) {
                        text.addAttribute(.font, value: UIFont.boldSystemFont(ofSize: font.pointSize), range: range)
                    }
                }
                text.enumerateAttribute(.link, in: all) { value, range, _ in
                    guard let url = value as? URL, ["https", "http"].contains(url.scheme?.lowercased() ?? "") else {
                        text.removeAttribute(.link, range: range)
                        return
                    }
                }
                result.append(text)
            } else {
                result.append(NSAttributedString(string: part, attributes: attrs))
            }
        }
        return result
    }
}

private final class Bubble: UITableViewCell, UITextViewDelegate {
    var removeMessage: (() -> Void)? {
        didSet {
            let actions = removeMessage.map { remove in
                [UIAccessibilityCustomAction(name: "删除消息") { _ in remove(); return true }]
            }
            accessibilityCustomActions = actions
            body.accessibilityCustomActions = actions
        }
    }

    // 长按正文时保留系统的复制与选取操作。
    func textView(_ textView: UITextView, editMenuForTextIn range: NSRange, suggestedActions: [UIMenuElement]) -> UIMenu? {
        guard let removeMessage else { return nil }
        return UIMenu(children: suggestedActions + [Self.deleteAction(removeMessage)])
    }

    static func deleteAction(_ remove: @escaping () -> Void) -> UIAction {
        UIAction(title: "删除消息", image: icon("trash"), attributes: .destructive) { _ in remove() }
    }

    private let body = UITextView()
    private let label = UILabel()
    private let note = UILabel()
    private let badge = UIImageView()
    private var portraitId: String?
    private let stack = UIStackView()
    private let glass = UIVisualEffectView()
    private var leading: NSLayoutConstraint!
    private var trailing: NSLayoutConstraint!
    private var fit: NSLayoutConstraint!
    private var textHeight: NSLayoutConstraint!
    private var idealWidth: CGFloat = 48
    private var position: Bool?
    private var rendered: String?
    private var fontSize: CGFloat = 0

    override init(style: UITableViewCell.CellStyle, reuseIdentifier: String?) {
        super.init(style: style, reuseIdentifier: reuseIdentifier)
        backgroundColor = .clear
        selectionStyle = .none
        for item in [label, note] {
            item.font = .preferredFont(forTextStyle: .footnote)
            item.textColor = .secondaryLabel
            item.numberOfLines = 2
            item.adjustsFontForContentSizeCategory = true
        }
        body.isScrollEnabled = false
        body.isEditable = false
        body.delegate = self
        body.adjustsFontForContentSizeCategory = true
        body.textContainer.lineFragmentPadding = 0
        body.textContainerInset = .zero
        body.backgroundColor = .clear
        body.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        stack.axis = .vertical
        stack.spacing = 4
        stack.addArrangedSubview(label)
        stack.addArrangedSubview(note)
        stack.addArrangedSubview(body)
        badge.contentMode = .scaleAspectFill
        badge.layer.cornerRadius = 15
        badge.clipsToBounds = true
        for item in [glass, badge, stack] { item.translatesAutoresizingMaskIntoConstraints = false }
        contentView.addSubview(glass)
        contentView.addSubview(badge)
        glass.contentView.addSubview(stack)
        leading = glass.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 52)
        trailing = glass.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -16)
        fit = glass.widthAnchor.constraint(equalToConstant: 46)
        fit.priority = UILayoutPriority(999)
        textHeight = body.heightAnchor.constraint(equalToConstant: 22)
        textHeight.priority = UILayoutPriority(999)
        let bottom = glass.bottomAnchor.constraint(equalTo: contentView.bottomAnchor, constant: -6)
        bottom.priority = UILayoutPriority(999)
        NSLayoutConstraint.activate([
            glass.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 6), bottom,
            fit, textHeight, glass.widthAnchor.constraint(lessThanOrEqualToConstant: 620),
            glass.widthAnchor.constraint(lessThanOrEqualTo: contentView.widthAnchor, multiplier: 0.78),
            glass.trailingAnchor.constraint(lessThanOrEqualTo: contentView.trailingAnchor, constant: -12),
            badge.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 14),
            badge.bottomAnchor.constraint(equalTo: glass.bottomAnchor, constant: -1),
            badge.widthAnchor.constraint(equalToConstant: 30), badge.heightAnchor.constraint(equalToConstant: 30),
            stack.leadingAnchor.constraint(equalTo: glass.contentView.leadingAnchor, constant: 14),
            stack.trailingAnchor.constraint(equalTo: glass.contentView.trailingAnchor, constant: -14),
            stack.topAnchor.constraint(equalTo: glass.contentView.topAnchor, constant: 10),
            stack.bottomAnchor.constraint(equalTo: glass.contentView.bottomAnchor, constant: -10),
        ])
    }
    required init?(coder: NSCoder) { nil }

    func apply(_ line: Line, defaultAvatar: String, portraits: BotPortraits?, restriction: String?) {
        let mine = line.role == "user"
        let action = (line.question != nil && restriction == nil) || line.file != nil
        let secondary = line.role == "tool" || line.role == "thinking"
        let error = line.role == "error"
        if position != mine {
            position = mine
            leading.isActive = false
            trailing.isActive = false
            (mine ? trailing : leading).isActive = true
            let effect = UIGlassEffect(style: .regular)
            if mine { effect.tintColor = UIColor(red: 0.008, green: 0.395, blue: 0.89, alpha: 0.96) }
            glass.effect = effect
            let end: CGFloat = mine ? 7 : 21
            glass.cornerConfiguration = .corners(topLeftRadius: .fixed(21), topRightRadius: .fixed(21),
                                                bottomLeftRadius: .fixed(mine ? 21 : 7), bottomRightRadius: .fixed(end))
        }
        let contrast: UIColor = mine ? .white : .secondaryLabel
        label.textColor = contrast
        note.textColor = contrast
        label.text = line.name
        label.isHidden = line.name.isEmpty
        let caption = [line.note.nilIfEmpty, restriction].compactMap { $0 }.joined(separator: " · ")
        note.text = caption.nilIfEmpty ?? (line.reference != nil ? "查看引用" : nil)
        note.isHidden = note.text == nil
        badge.isHidden = mine || secondary || line.question != nil || line.file != nil || error
        portraitId = badge.isHidden ? nil : (line.avatar ?? defaultAvatar)
        if let name = portraitId {
            badge.image = portraits?.image(name) { [weak self] image in
                if self?.portraitId == name { self?.badge.image = image }
            } ?? roleImage(name) ?? ClientProduct.bot.logo
        } else { badge.image = nil }
        leading.constant = badge.isHidden ? 16 : 52
        glass.isUserInteractionEnabled = !action && line.reference == nil
        body.isSelectable = !action
        let font = UIFont.preferredFont(forTextStyle: secondary ? .footnote : .body)
        let key = line.role + "\u{0}" + line.text
        if rendered != key || fontSize != font.pointSize {
            let text: NSAttributedString
            if mine || action || error || secondary {
                text = NSAttributedString(string: line.text, attributes: [
                    .font: font, .foregroundColor: mine ? UIColor.white : error ? UIColor.systemRed : secondary ? UIColor.secondaryLabel : UIColor.label
                ])
            } else { text = line.text.renderedMarkdown(font: font) }
            body.attributedText = text
            rendered = key
            fontSize = font.pointSize
        }
        let limit = CGSize(width: 592, height: CGFloat.greatestFiniteMagnitude)
        let measured = body.attributedText.boundingRect(with: limit, options: [.usesLineFragmentOrigin, .usesFontLeading], context: nil)
        let width = max(measured.width, label.isHidden ? 0 : label.intrinsicContentSize.width,
                        note.isHidden ? 0 : note.intrinsicContentSize.width)
        idealWidth = min(620, max(44, ceil(width) + 30))
        measure(contentView.bounds.width)
        accessoryType = action ? .disclosureIndicator : .none
        accessibilityTraits = action ? .button : []
    }

    private func measure(_ available: CGFloat) {
        let width = min(idealWidth, floor(0.78 * max(100, available)))
        fit.constant = width
        let textSize = body.sizeThatFits(CGSize(width: width - 28, height: CGFloat.greatestFiniteMagnitude))
        textHeight.constant = max(20, ceil(textSize.height))
    }
    override func systemLayoutSizeFitting(_ targetSize: CGSize, withHorizontalFittingPriority horizontal: UILayoutPriority,
                                          verticalFittingPriority vertical: UILayoutPriority) -> CGSize {
        measure(targetSize.width - (accessoryType == .none ? 0 : 34))
        return super.systemLayoutSizeFitting(targetSize, withHorizontalFittingPriority: horizontal, verticalFittingPriority: vertical)
    }
}

class ConversationPage: UIViewController, UITableViewDelegate, UITableViewDataSource, UITextViewDelegate {
    let api: API
    let table = UITableView()
    let field = UITextView()
    let placeholder = UILabel()
    let composer = UIStackView()
    let status = ProgressLine()
    let tools = UIStackView()
    let send = UIButton(configuration: .filled())
    let stop = UIButton(type: .system)
    let modelButton = UIButton(type: .system)
    private let modelMenu = ModelPicker()
    lazy var surface = ComposerSurface(input: composer)
    var lines: [Line] = []
    private var displayed: [Line] = []
    private var displayedAvatar = ""
    var portraits: BotPortraits?
    var avatar = "codaAvatar"
    var modelId = ""
    private var changingModel = false
    private var answering: Set<String> = []
    private weak var questionPanel: UIViewController?
    private var openedQuestion: (card: Record, context: String)?
    var catalog: [ClientModel] = []
    var busy = false {
        didSet {
            if busy != oldValue { setStatus(busy ? "正在思考…" : "") }
            updateActions()
        }
    }
    var canWrite = true { didSet { updateActions() } }
    var liveTask: Task<Void, Never>?
    private var rendering: Task<Void, Never>?
    private var fieldHeight: NSLayoutConstraint!
    private var backgroundTask: UIBackgroundTaskIdentifier = .invalid

    init(_ api: API) {
        self.api = api
        super.init(nibName: nil, bundle: nil)
    }
    required init?(coder: NSCoder) { nil }
    deinit { liveTask?.cancel(); rendering?.cancel() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        table.backgroundColor = .clear
        table.delegate = self
        table.dataSource = self
        table.separatorStyle = .none
        table.keyboardDismissMode = .interactive
        table.rowHeight = UITableView.automaticDimension
        table.estimatedRowHeight = 76
        table.register(Bubble.self, forCellReuseIdentifier: "bubble")
        field.backgroundColor = .clear
        field.textContainerInset = .init(top: 10, left: 4, bottom: 10, right: 4)
        field.font = .preferredFont(forTextStyle: .body)
        field.adjustsFontForContentSizeCategory = true
        field.accessibilityLabel = "消息"
        field.delegate = self
        placeholder.font = field.font
        placeholder.adjustsFontForContentSizeCategory = true
        registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { (page: ConversationPage, _: UITraitCollection) in
            page.field.font = .preferredFont(forTextStyle: .body, compatibleWith: page.traitCollection)
            page.placeholder.font = page.field.font
            page.textViewDidChange(page.field)
        }
        placeholder.textColor = .placeholderText
        placeholder.isUserInteractionEnabled = false
        placeholder.translatesAutoresizingMaskIntoConstraints = false
        field.addSubview(placeholder)
        NSLayoutConstraint.activate([
            placeholder.leadingAnchor.constraint(equalTo: field.frameLayoutGuide.leadingAnchor, constant: 9),
            placeholder.topAnchor.constraint(equalTo: field.frameLayoutGuide.topAnchor, constant: 10),
            placeholder.trailingAnchor.constraint(lessThanOrEqualTo: field.frameLayoutGuide.trailingAnchor, constant: -8)
        ])
        fieldHeight = field.heightAnchor.constraint(equalToConstant: 44)
        fieldHeight.isActive = true
        composer.axis = .vertical
        composer.isLayoutMarginsRelativeArrangement = true
        composer.directionalLayoutMargins = .init(top: 4, leading: 11, bottom: 10, trailing: 11)
        composer.spacing = 2
        composer.addArrangedSubview(field)
        composer.addArrangedSubview(tools)
        tools.alignment = .center
        tools.spacing = 8
        var picker = UIButton.Configuration.glass()
        picker.cornerStyle = .capsule
        picker.image = icon("chevron.down")
        picker.preferredSymbolConfigurationForImage = .init(pointSize: 10, weight: .semibold)
        picker.imagePadding = 6
        picker.imagePlacement = .trailing
        picker.contentInsets = .init(top: 4, leading: 13, bottom: 4, trailing: 13)
        picker.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attributes in
            var attributes = attributes
            attributes.font = UIFontMetrics(forTextStyle: .subheadline).scaledFont(for: .systemFont(ofSize: 15), maximumPointSize: 19)
            return attributes
        }
        picker.titleLineBreakMode = .byTruncatingTail
        modelButton.configuration = picker
        modelButton.heightAnchor.constraint(equalToConstant: 40).isActive = true
        modelButton.titleLabel?.lineBreakMode = .byTruncatingTail
        modelButton.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        modelButton.setTitle("选择模型", for: .normal)
        modelButton.addAction(UIAction { [weak self] _ in self?.pickModel() }, for: .primaryActionTriggered)
        modelMenu.menu = UIMenu(children: [ModelMenu.deferred { [weak self] in
            guard let self, canWrite, !busy else { return [] }
            return try await modelActions()
        }])
        tools.addArrangedSubview(UIView())
        tools.addArrangedSubview(modelButton)
        stop.setImage(icon("stop.circle.fill"), for: .normal)
        stop.accessibilityLabel = "停止"
        stop.addAction(touchAction(.stop) { [weak self] _ in self?.stopTurn() }, for: .touchUpInside)
        send.configurationUpdateHandler = { button in
            var style = UIButton.Configuration.filled()
            style.image = icon("arrow.up")
            style.preferredSymbolConfigurationForImage = .init(pointSize: 19, weight: .semibold)
            style.cornerStyle = .capsule
            style.contentInsets = .zero
            style.baseBackgroundColor = .label
            style.baseForegroundColor = .systemBackground
            button.configuration = style
        }
        send.accessibilityLabel = "发送"
        send.addAction(UIAction { [weak self] _ in self?.submit() }, for: .touchUpInside)
        for button in [stop, send] {
            tools.addArrangedSubview(button)
            let width = button.widthAnchor.constraint(equalToConstant: 40)
            width.priority = UILayoutPriority(999)
            width.isActive = true
            button.heightAnchor.constraint(equalToConstant: 40).isActive = true
        }
        let panel = UIStackView(arrangedSubviews: [status, surface.transcript, surface])
        panel.axis = .vertical
        panel.spacing = 6
        for sub in [table, panel] { sub.translatesAutoresizingMaskIntoConstraints = false; view.addSubview(sub) }
        let safe = view.safeAreaLayoutGuide
        view.addSubview(modelMenu)
        modelMenu.align(above: modelButton)
        let bottom = panel.bottomAnchor.constraint(equalTo: safe.bottomAnchor, constant: -6)
        bottom.priority = .defaultHigh
        NSLayoutConstraint.activate([
            table.topAnchor.constraint(equalTo: safe.topAnchor), table.bottomAnchor.constraint(equalTo: panel.topAnchor, constant: -6),
            table.leadingAnchor.constraint(equalTo: safe.leadingAnchor), table.trailingAnchor.constraint(equalTo: safe.trailingAnchor),
            panel.centerXAnchor.constraint(equalTo: safe.centerXAnchor), panel.leadingAnchor.constraint(greaterThanOrEqualTo: safe.leadingAnchor, constant: 12),
            panel.widthAnchor.constraint(lessThanOrEqualToConstant: 800),
            panel.bottomAnchor.constraint(lessThanOrEqualTo: view.keyboardLayoutGuide.topAnchor, constant: -6), bottom
        ])
        let width = panel.widthAnchor.constraint(equalTo: safe.widthAnchor, constant: -24)
        width.priority = .defaultHigh
        width.isActive = true
        updateActions()
        NotificationCenter.default.addObserver(self, selector: #selector(resume), name: UIApplication.willEnterForegroundNotification, object: nil)
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        let available = tools.bounds.width
        guard available > 0 else { return }
        let compact = available < 316
        let spacing: CGFloat = compact ? 4 : 8
        guard tools.spacing != spacing else { return }
        tools.spacing = spacing
        let margin: CGFloat = compact ? 7 : 13
        modelButton.configuration?.contentInsets = .init(top: 4, leading: margin, bottom: 4, trailing: margin)
    }

    @objc func resume() {}
    func stopWatching() {
        liveTask?.cancel()
        liveTask = nil
        endBackground()
    }
    func beginBackground() {
        endBackground()
        backgroundTask = UIApplication.shared.beginBackgroundTask(withName: "完成对话") { [weak self] in self?.endBackground() }
    }
    func endBackground() {
        guard backgroundTask != .invalid else { return }
        UIApplication.shared.endBackgroundTask(backgroundTask)
        backgroundTask = .invalid
    }

    func setStatus(_ text: String, _ phase: PixelStatusKind? = nil) {
        status.show(text, phase ?? (busy ? .thinking : nil))
    }
    func addTool(_ symbol: String, _ title: String, leading: Bool = false, action: @escaping () -> Void) -> UIButton {
        var config = UIButton.Configuration.glass()
        config.cornerStyle = .capsule
        config.preferredSymbolConfigurationForImage = .init(pointSize: 18)
        config.contentInsets = .zero
        let button = UIButton(configuration: config)
        button.accessibilityLabel = title
        button.setImage(icon(symbol), for: .normal)
        button.addAction(UIAction { _ in action() }, for: .touchUpInside)
        // 隐藏群聊不使用的内核按钮时，让 UIStackView 能收起它的宽度。
        let width = button.widthAnchor.constraint(equalToConstant: 40)
        width.priority = UILayoutPriority(999)
        width.isActive = true
        button.heightAnchor.constraint(equalToConstant: 40).isActive = true
        tools.insertArrangedSubview(button, at: leading ? 0 : max(0, tools.arrangedSubviews.count - 2))
        return button
    }
    var hasInput: Bool { !field.text.trimmed.isEmpty }
    var allowAppend: Bool { false }
    func updateActions() {
        guard isViewLoaded else { return }
        closeExpiredQuestion()
        stop.isHidden = !busy
        stop.isEnabled = canWrite
        send.isHidden = busy && !allowAppend
        send.isEnabled = hasInput && canWrite && !changingModel && (!busy || allowAppend)
        field.isEditable = canWrite && !surface.listening
        modelButton.isEnabled = !busy && canWrite && !changingModel
        placeholder.isHidden = !field.text.isEmpty
        surface.light.set(active: busy || field.isFirstResponder || surface.listening, listening: surface.listening)
    }

    func textViewDidChange(_ textView: UITextView) {
        fieldHeight.constant = min(160, max(44, field.sizeThatFits(CGSize(width: max(1, field.bounds.width), height: .greatestFiniteMagnitude)).height))
        updateActions()
    }
    func textViewDidBeginEditing(_ textView: UITextView) { updateActions() }
    func textViewDidEndEditing(_ textView: UITextView) { updateActions() }
    override var keyCommands: [UIKeyCommand]? {
        [UIKeyCommand(input: "\r", modifierFlags: .command, action: #selector(keySend))]
    }
    @objc private func keySend() { if send.isEnabled { submit() } }
    func submit() {}
    func stopTurn() {}
    func answer(_ q: Record, _ input: Record) async throws {}
    func openFile(_ file: Record) {}
    func modelName(_ id: String) -> String {
        if let model = catalog.first(where: { $0.modelId == id }) { return model.label }
        if id.hasPrefix("custom:") { return id.split(separator: ":", maxSplits: 2).last.map(String.init) ?? "选择模型" }
        return id
    }

    func selectModel(_ id: String) async throws {
        modelId = id
        modelButton.setTitle(modelName(id), for: .normal)
    }
    var conversationContext: String { "" }
    func pickModel() {
        guard modelButton.isEnabled, !modelButton.isHidden else { return }
        TouchFeedback.play(.tap)
        modelMenu.reveal()
    }
    func modelActions() async throws -> [UIMenuElement] {
        let context = conversationContext
        let models = try await api.models()
        guard context == conversationContext, canWrite, !busy else { return [] }
        guard !models.isEmpty else {
            throw ServiceError(api.device == nil ? "暂无可用模型，请先登录或添加供应商" : "电脑账号当前没有可用模型")
        }
        catalog = models
        return ModelMenu.choices(models, selected: modelId) { [weak self] id in
            guard let self, context == conversationContext, !changingModel, !busy, canWrite, id != modelId else { return }
            changingModel = true
            updateActions()
            performTask {
                defer { self.changingModel = false; self.updateActions() }
                guard context == self.conversationContext, self.canWrite, !self.busy else { return }
                try await self.selectModel(id)
            }
        }
    }

    func render(_ toBottom: Bool = false) {
        closeExpiredQuestion()
        rendering?.cancel()
        rendering = nil
        let nearEnd = table.contentOffset.y + table.bounds.height >= table.contentSize.height - 70
        let follow = toBottom || (nearEnd && !table.isDragging && !table.isDecelerating)
        let previous = displayed
        displayed = lines
        let sameAvatar = displayedAvatar == avatar
        displayedAvatar = avatar
        if !toBottom && previous.count == displayed.count && sameAvatar {
            let changed = displayed.indices.compactMap { i -> IndexPath? in
                let a = previous[i], b = displayed[i]
                if a.id == b.id && a.text == b.text && a.role == b.role && a.note == b.note &&
                    a.name == b.name && a.avatar == b.avatar && a.reference == b.reference && a.removal == b.removal &&
                    a.question.flatMap(questionRestriction) == b.question.flatMap(questionRestriction) {
                    return nil
                }
                return IndexPath(row: i, section: 0)
            }
            if changed.isEmpty { return }
            UIView.performWithoutAnimation { table.reconfigureRows(at: changed) }
        } else {
            table.reloadData()
        }
        if follow && !displayed.isEmpty {
            table.layoutIfNeeded()
            table.scrollToRow(at: IndexPath(row: displayed.count - 1, section: 0), at: .bottom, animated: false)
        }
    }

    func questionRestriction(_ card: Record) -> String? {
        card.flag("desktopOnly") ? "仅可在电脑上处理" : nil
    }

    func showPending(_ question: Record) {
        let prompt = question.flag("permission") ? "等你授权…" : "等你回答…"
        setStatus(questionRestriction(question) ?? prompt, .asking)
    }

    func increment(_ event: Record, kernel: String? = nil) {
        let type = event.text("type")
        let id = event.text("blockId", event.text("id", type))
        switch type {
        case "thinking":
            setStatus("正在思考…", .thinking)
            return
        case "text":
            setStatus("正在回复…", .writing)
            let index = lines.lastIndex { $0.id == id }
            let content = event.text("content", (index.map { lines[$0].text } ?? "") + event.text("delta"))
            if let index {
                lines[index].text = content
                if let kernel { lines[index].kernel = kernel }
            } else {
                var row = Line(content, role: type, id: id)
                row.kernel = kernel
                lines.append(row)
            }
        case "question", "questionSettled":
            let callId = event.text("callId")
            guard !callId.isEmpty else { return }
            let position = lines.firstIndex { $0.question != nil && $0.id == callId }
            if type == "questionSettled" || event.flag("answered") {
                if let position { lines.remove(at: position) }
                if let pending = lines.last(where: { $0.question != nil })?.question { showPending(pending) }
                else { setStatus("正在思考…", .thinking) }
            } else {
                showPending(event)
                if let position { lines[position] = .prompt(event) } else { lines.append(.prompt(event)) }
            }
            closeExpiredQuestion()
        case "tool":
            let tool = event.object("tool")
            let name = tool.text("name")
            let question = tool.object("question")
            if !question.isEmpty && !question.flag("answered") {
                showPending(question)
            } else if tool.text("status") != "running" {
                setStatus("正在思考…", .thinking)
            } else {
                let phase: PixelStatusKind
                if name.range(of: "search|find|grep|glob|fetch|read|list|lookup|inspect|query|browse|get", options: [.regularExpression, .caseInsensitive]) != nil {
                    phase = .searching
                } else if name.range(of: "write|edit|draft|create|save|update|patch|append|compose|generate|post|send", options: [.regularExpression, .caseInsensitive]) != nil {
                    phase = .writing
                } else { phase = .running }
                setStatus(tool.text("title", name.nilIfEmpty ?? "正在处理…"), phase)
            }
        case "error":
            lines.append(Line(event.text("message", "本轮未完成") + (event.flag("noCharge") ? "（本次未扣费）" : ""), role: "error"))
        default: return
        }
        guard rendering == nil else { return }
        rendering = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(65))
            if Task.isCancelled { return }
            self?.rendering = nil
            self?.render()
        }
    }

    func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int { displayed.count }
    func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        guard displayed.indices.contains(indexPath.row),
              let cell = tableView.dequeueReusableCell(withIdentifier: "bubble", for: indexPath) as? Bubble else { return UITableViewCell() }
        let line = displayed[indexPath.row]
        cell.removeMessage = removalAction(for: line)
        cell.apply(line, defaultAvatar: displayedAvatar, portraits: portraits, restriction: line.question.flatMap(questionRestriction))
        return cell
    }

    func findInConversation(room: Bool) {
        guard presentedViewController == nil else { return }
        field.resignFirstResponder()
        let context = conversationContext
        let page = ChatFindPage(lines: displayed, room: room) { [weak self] id in
            guard let self, conversationContext == context, viewIfLoaded?.window != nil else { return }
            guard let row = displayed.firstIndex(where: { $0.id == id }) else {
                showError(ServiceError("对话内容已更新，请重新查找"))
                return
            }
            let target = IndexPath(row: row, section: 0)
            table.scrollToRow(at: target, at: .middle, animated: false)
            table.layoutIfNeeded()
            table.selectRow(at: target, animated: false, scrollPosition: .none)
            table.deselectRow(at: target, animated: !UIAccessibility.isReduceMotionEnabled)
            UIAccessibility.post(notification: .layoutChanged, argument: table.cellForRow(at: target))
        }
        sheet(page)
    }

    func removalAction(for line: Line) -> (() -> Void)? { nil }

    func refreshMessageActions() {
        for index in table.indexPathsForVisibleRows ?? [] where displayed.indices.contains(index.row) {
            let cell = table.cellForRow(at: index) as? Bubble
            cell?.removeMessage = removalAction(for: displayed[index.row])
        }
    }

    func tableView(_ tableView: UITableView, trailingSwipeActionsConfigurationForRowAt indexPath: IndexPath) -> UISwipeActionsConfiguration? {
        guard displayed.indices.contains(indexPath.row), let remove = removalAction(for: displayed[indexPath.row]) else { return nil }
        let action = UIContextualAction(style: .destructive, title: "删除") { _, _, complete in
            complete(false)
            remove()
        }
        action.image = icon("trash")
        let swipe = UISwipeActionsConfiguration(actions: [action])
        swipe.performsFirstActionWithFullSwipe = false
        return swipe
    }

    func tableView(_ tableView: UITableView, contextMenuConfigurationForRowAt indexPath: IndexPath,
                   point: CGPoint) -> UIContextMenuConfiguration? {
        guard displayed.indices.contains(indexPath.row), let remove = removalAction(for: displayed[indexPath.row]) else { return nil }
        return UIContextMenuConfiguration(identifier: nil, previewProvider: nil) { actions in
            UIMenu(children: actions + [Bubble.deleteAction(remove)])
        }
    }

    func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        guard displayed.indices.contains(indexPath.row) else { return }
        let line = displayed[indexPath.row]
        if let file = line.file { TouchFeedback.play(.tap); openFile(file) }
        else if let q = line.question { openQuestion(q) }
        else if let reference = line.reference, let index = displayed.firstIndex(where: { $0.id == reference }) {
            TouchFeedback.play(.selection)
            tableView.scrollToRow(at: IndexPath(row: index, section: 0), at: .middle, animated: true)
        }
    }

    private func canAnswer(_ card: Record, context: String) -> Bool {
        let id = card.text("callId")
        guard canWrite, context == conversationContext, !id.isEmpty,
              questionRestriction(card) == nil, !card.flag("answered") else { return false }
        // 重连会重新计算截止时间，快照也不含增量事件号。其余请求内容必须一致。
        func content(_ record: Record) -> Record {
            record.filter { $0.key != "eventId" && $0.key != "deadlineMs" }
        }
        return lines.contains { line in
            guard line.id == id, let current = line.question, questionRestriction(current) == nil else { return false }
            return NSDictionary(dictionary: content(current)).isEqual(to: content(card))
        }
    }

    private func closeExpiredQuestion() {
        guard let panel = questionPanel else { openedQuestion = nil; return }
        guard let openedQuestion, !canAnswer(openedQuestion.card, context: openedQuestion.context) else { return }
        questionPanel = nil
        self.openedQuestion = nil
        if !panel.isBeingDismissed { panel.dismiss(animated: true) }
    }

    private func openQuestion(_ q: Record) {
        guard questionRestriction(q) == nil, presentedViewController == nil else { return }
        guard canWrite else { showError(ServiceError("请先接管当前会话")); return }
        let context = conversationContext
        let id = q.text("callId")
        guard !answering.contains(id), canAnswer(q, context: context) else { return }
        // 界面展示时与实际提交前都要核对请求，电脑可能在这期间处理或收回。
        TouchFeedback.play(.tap)
        askQuestion(q) { [weak self] input in
            self?.performTask { [weak self] in
                guard let self, canAnswer(q, context: context), answering.insert(id).inserted else { return }
                defer { answering.remove(id) }
                do { try await answer(q, input) }
                catch {
                    if canAnswer(q, context: context) { throw error }
                    return
                }
                guard context == conversationContext else { return }
                TouchFeedback.play(.success, from: self)
                lines.removeAll { $0.question != nil && $0.id == id }
                render()
            }
        }
        questionPanel = presentedViewController
        openedQuestion = (q, context)
    }

    func askQuestion(_ q: Record, reply: @escaping (Record) -> Void) {
        let permission = q.flag("permission")
        let title = q.text("title", permission ? "需要授权" : "需要回答")
        var message = q.text("question", q.text("message"))
        if permission, let args = q["toolArgs"] {
            // 只展示宿主随卡片提供的内容，不从工具历史补入原始参数。
            if let text = args as? String, !text.isEmpty {
                message += "\n\n" + text
            } else if JSONSerialization.isValidJSONObject(args),
                      let data = try? JSONSerialization.data(withJSONObject: args, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]) {
                message += "\n\n" + String(decoding: data, as: UTF8.self)
            }
        }
        let alert = UIAlertController(title: title, message: message, preferredStyle: .alert)
        let names = (q["options"] as? [String]) ?? (permission ? [] : q.rows("botChoice").map { $0.text("label", $0.text("name")) })
        var seen = Set<String>()
        let options = names.filter { !$0.isEmpty && seen.insert($0).inserted }
        if !permission && q.flag("multiple") && !options.isEmpty {
            choose(title, rows: options.map { Item($0, id: $0) }, multiple: true) { ids in
                if !ids.isEmpty { reply(["answer": ids.joined(separator: "、")]) }
            }
            return
        }
        for name in options {
            let reject = permission && name == "拒绝"
            alert.addAction(dialogAction(title: name, style: reject ? .destructive : .default) { _ in
                reply(["answer": name])
            })
        }
        if options.isEmpty && !permission {
            alert.addTextField()
            alert.addAction(dialogAction(title: "回答", style: .default) { [weak alert] _ in
                if let value = alert?.textFields?.first?.text?.trimmed.nilIfEmpty { reply(["answer": value]) }
            })
        }
        if permission && !options.contains("拒绝") {
            alert.addAction(dialogAction(title: "拒绝", style: .destructive) { _ in reply(["cancelled": true]) })
        } else if !permission {
            alert.addAction(dialogAction(title: "跳过", style: .destructive) { _ in reply(["skipped": true]) })
        }
        alert.addAction(dialogAction(title: "稍后", style: .cancel))
        present(alert, animated: true)
    }
}
