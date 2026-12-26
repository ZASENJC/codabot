import UIKit
import PhotosUI
import UniformTypeIdentifiers

/// 接力对话的输入透传（HD-D9）：输入行左侧「+」给出照片、文件与命令，输入框上方列出计划、任务和排队。
/// 附件先写进电脑工程的 `assets/chat/`，发送时只带相对路径，由电脑按内核交给 Work 回合、ACP 或远程终端。
@MainActor
final class HarnessInput: NSObject, PHPickerViewControllerDelegate, UIDocumentPickerDelegate {
    struct Command {
        let insert: String
        let title: String
        let detail: String
    }

    private weak var page: ConversationPage?
    private let directory: String
    private let strip = AttachmentStrip()
    private let dock = UIStackView()
    private var button: UIButton?
    private weak var picker: UIViewController?
    private(set) var files: [Attachment] = []
    private(set) var importing = false
    /// 当前能否加附件（如 Coda 回复进行中只能追加文字）。
    var attachable = true { didSet { refresh() } }
    /// 打开「+」或输入 `/` 时生成命令清单。
    var commands: (() async throws -> [Command])?
    /// 不带斜杠的命令名或说法也提示（远程 CLI 的固定命令）。技能清单长、说明随意，只认斜杠。
    var plainCommands = false
    /// 「+」里额外的页面入口（Git 变更、终端等桌面面板对应的手机页面）。
    var panels: () -> [UIMenuElement] = { [] }
    /// 可以用 `@` 引用工程文件（远程终端的文件在远端，不提供）。
    var relay: HarnessRelay?
    private var suggest: FileSuggest?
    private var guide: CommandSuggest?
    /// 附件增减后通知页面刷新发送按钮。
    var changed: () -> Void = {}

    init(page: ConversationPage, directory: String) {
        self.page = page
        self.directory = directory
        super.init()
    }

    func install() {
        guard let page else { return }
        dock.axis = .vertical
        dock.spacing = 0
        dock.isHidden = true
        page.composer.insertArrangedSubview(strip, at: 0)
        page.composer.insertArrangedSubview(dock, at: 0)
        if let relay {
            let suggest = FileSuggest(relay, directory: directory, page: page)
            page.composer.insertArrangedSubview(suggest, at: 0)
            self.suggest = suggest
        }
        if let commands {
            let guide = CommandSuggest(page: page, plain: plainCommands, load: commands)
            page.composer.insertArrangedSubview(guide, at: 0)
            self.guide = guide
        }
        page.draftMoved = { [weak self] in
            self?.suggest?.update()
            self?.guide?.update()
        }
        strip.preview = { [weak self] path in
            guard let self, let page = self.page, let file = files.first(where: { $0.path == path }) else { return }
            page.performTask { [weak self] in
                let preview = try await Preview.make(file.data, name: file.name)
                guard let self, let page = self.page, files.contains(where: { $0.path == path }),
                      page.viewIfLoaded?.window != nil, page.presentedViewController == nil else { return }
                page.present(preview, animated: true)
            }
        }
        strip.remove = { [weak self] path in
            guard let self else { return }
            files.removeAll { $0.path == path }
            refresh()
        }
        let plus = page.addTool("plus", "附件与命令", leading: true) {}
        plus.enableTouchMenu()
        // 按钮在屏幕底部，系统默认会把清单倒过来，常用命令就落到最后
        plus.preferredMenuElementOrder = .fixed
        plus.menu = UIMenu(children: [ModelMenu.deferred { [weak self] in try await self?.menu() ?? [] }])
        button = plus
        refresh()
    }

    var isEmpty: Bool { files.isEmpty }

    private func refresh() {
        strip.display(files)
        button?.isEnabled = page?.canWrite == true && !importing
        changed()
    }

    func setEnabled(_ enabled: Bool) {
        button?.isEnabled = enabled && !importing
    }

    private func menu() async throws -> [UIMenuElement] {
        var sections: [UIMenuElement] = []
        let remaining = Attachment.countLimit - files.count
        if attachable {
            let photo = touchAction(title: "照片", image: icon("photo")) { [weak self] _ in self?.pickPhotos(remaining) }
            let file = touchAction(title: "文件", image: icon("folder")) { [weak self] _ in self?.pickFiles() }
            if remaining <= 0 { photo.attributes = .disabled; file.attributes = .disabled }
            sections.append(UIMenu(options: .displayInline, children: [file, photo]))
        }
        let panels = panels()
        if !panels.isEmpty { sections.append(UIMenu(options: .displayInline, children: panels.reversed())) }
        if let commands {
            let list: [Command]
            do { list = try await commands() } catch {
                list = []
                sections.append(UIAction(title: "命令清单加载失败", image: icon("exclamationmark.circle"), attributes: .disabled) { _ in })
            }
            if !list.isEmpty {
                let actions = list.map { item -> UIMenuElement in
                    let action = touchAction(.selection, title: item.title) { [weak self] _ in self?.insert(item.insert) }
                    action.subtitle = item.detail.nilIfEmpty
                    return action
                }
                let grouped: [UIMenuElement] = actions.count > 12
                    ? [UIMenu(title: "命令与技能", image: icon("command"), children: actions)]
                    : actions
                sections.append(UIMenu(title: actions.count > 12 ? "" : "命令与技能", options: .displayInline, children: grouped))
            }
        }
        return sections.reversed()
    }

    /// 命令写在正文开头，保留已输入的内容。
    private func insert(_ command: String) {
        guard let page else { return }
        let text = page.field.text ?? ""
        let rest = text.replacingOccurrences(of: #"^\s*[/$][^\s]*\s*"#, with: "", options: .regularExpression)
        page.field.text = command + rest
        page.textViewDidChange(page.field)
        page.field.becomeFirstResponder()
    }

    /// 从文件页引用：写在光标处，前面留一个空格。
    func quote(_ path: String) {
        guard let page else { return }
        let field = page.field
        let before = (field.text as NSString).substring(to: min(field.selectedRange.location, (field.text as NSString).length))
        let gap = before.isEmpty || before.last?.isWhitespace == true ? "" : " "
        field.insertText(gap + ProjectFiles.mention(path) + " ")
    }

    private func pickPhotos(_ remaining: Int) {
        guard remaining > 0 else { return }
        var config = PHPickerConfiguration()
        config.filter = .images
        config.selectionLimit = remaining
        config.selection = .ordered
        let picker = PHPickerViewController(configuration: config)
        picker.delegate = self
        present(picker)
    }

    private func pickFiles() {
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.data], asCopy: true)
        picker.allowsMultipleSelection = true
        picker.delegate = self
        present(picker)
    }

    private func present(_ picker: UIViewController) {
        guard let page, page.presentedViewController == nil, self.picker == nil else { return }
        self.picker = picker
        page.present(picker, animated: true)
    }

    func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
        picker.dismiss(animated: true)
        load(from: picker, items: results) { result in
            let bytes: Data = try await withCheckedThrowingContinuation { continuation in
                result.itemProvider.loadObject(ofClass: UIImage.self) { item, error in
                    guard let jpeg = (item as? UIImage)?.jpegData(compressionQuality: 0.88) else {
                        continuation.resume(throwing: error ?? ServiceError("照片读取失败"))
                        return
                    }
                    continuation.resume(returning: jpeg)
                }
            }
            return try Attachment(name: "照片.jpg", mime: "image/jpeg", data: bytes)
        }
    }

    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        load(from: controller, items: urls) { try await Attachment.load($0, local: false, documents: false) }
    }

    func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
        if picker === controller { picker = nil }
    }

    private func load<Selection>(from source: UIViewController, items: [Selection],
                                 read: @escaping (Selection) async throws -> Attachment) {
        guard picker === source else { return }
        picker = nil
        guard let page, !items.isEmpty, !importing else { return }
        guard files.count + items.count <= Attachment.countLimit else {
            page.showError(ServiceError("最多 \(Attachment.countLimit) 个附件"))
            return
        }
        importing = true
        refresh()
        page.performTask { [weak self] in
            guard let self else { return }
            defer { importing = false; refresh() }
            // 选中的一批按原顺序加入，任一读取失败则整批不加。
            var batch: [Attachment] = []
            for selection in items {
                batch.append(try await read(selection))
            }
            let total = (files + batch).reduce(0) { $0 + $1.data.count }
            guard files.count + batch.count <= Attachment.countLimit, total <= Attachment.byteLimit else {
                throw ServiceError("最多 \(Attachment.countLimit) 个附件，合计 60 MB")
            }
            files.append(contentsOf: batch)
            TouchFeedback.play(.selection)
        }
    }

    /// 发送前把附件写进电脑工程，返回给 `prompt` 的 `attachments`。成功发出后再调用 `clear(_:)`。
    func upload(_ items: [Attachment]) async throws -> [Record] {
        guard let page, !items.isEmpty else { return [] }
        return try await page.api.upload(items, directory: directory)
    }

    func clear(_ sent: [Attachment]) {
        files.removeAll { file in sent.contains { $0.path == file.path } }
        refresh()
    }

    // MARK: 输入框上方的计划、任务与排队

    struct DockRow {
        let symbol: String
        let title: String
        let menu: [UIMenuElement]
    }

    func showDock(_ rows: [DockRow]) {
        dock.arrangedSubviews.forEach { $0.removeFromSuperview() }
        for row in rows {
            var config = UIButton.Configuration.plain()
            config.image = icon(row.symbol)
            config.preferredSymbolConfigurationForImage = .init(pointSize: 13, weight: .medium)
            config.imagePadding = 6
            config.title = row.title
            config.titleLineBreakMode = .byTruncatingTail
            config.baseForegroundColor = .secondaryLabel
            config.contentInsets = .init(top: 6, leading: 6, bottom: 6, trailing: 6)
            config.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { input in
                var output = input
                output.font = UIFontMetrics(forTextStyle: .footnote).scaledFont(for: .systemFont(ofSize: 13), maximumPointSize: 16)
                return output
            }
            let item = UIButton(configuration: config)
            item.contentHorizontalAlignment = .leading
            item.menu = UIMenu(children: row.menu)
            item.enableTouchMenu()
            item.preferredMenuElementOrder = .fixed
            dock.addArrangedSubview(item)
        }
        dock.isHidden = rows.isEmpty
    }

    /// ACP 计划条目（`title` / `status`：pending、in_progress、done、skipped、failed）→ 一行摘要与逐项菜单。
    static func planRow(_ plan: [Record]) -> DockRow? {
        guard !plan.isEmpty else { return nil }
        let finished = ["done", "skipped"]
        let done = plan.filter { finished.contains($0.text("status")) }.count
        let current = plan.first { $0.text("status") == "in_progress" } ?? plan.first { !finished.contains($0.text("status")) }
        let title = "计划 \(done)/\(plan.count)" + (current.map { " · " + $0.text("title") } ?? "")
        let items = plan.map { entry -> UIMenuElement in
            let status = entry.text("status")
            let symbol = switch status {
            case "done": "checkmark.circle"
            case "skipped": "minus.circle"
            case "failed": "exclamationmark.circle"
            case "in_progress": "circle.dotted"
            default: "circle"
            }
            return UIAction(title: entry.text("title"), image: icon(symbol),
                            attributes: finished.contains(status) ? .disabled : []) { _ in }
        }
        return DockRow(symbol: "list.bullet", title: title, menu: items)
    }

    /// 远程终端状态槽里的子代理与后台任务（`kind` / `status` / `title` / `activity` / `elapsed`）。
    static func taskRow(_ tasks: [Record], background: [String], openTerminal: (() -> Void)?,
                        manage: @escaping () -> Void = {}) -> DockRow? {
        guard !tasks.isEmpty || !background.isEmpty else { return nil }
        let agents = tasks.filter { $0.text("kind") == "subagent" }.count
        let others = tasks.count - agents
        var parts: [String] = []
        if agents > 0 { parts.append("子代理 \(agents)") }
        if others > 0 { parts.append("后台任务 \(others)") }
        if parts.isEmpty { parts = background }
        var items = tasks.map { task -> UIMenuElement in
            let action = UIAction(title: task.text("title"), image: icon(task.text("kind") == "subagent" ? "person.2" : "terminal")) { _ in }
            action.subtitle = [task.text("activity"), task.text("elapsed")].filter { !$0.isEmpty }.joined(separator: " · ").nilIfEmpty
            return action
        }
        if tasks.isEmpty {
            items = background.map { name -> UIMenuElement in UIAction(title: name, image: icon("terminal")) { _ in } }
        }
        if let openTerminal {
            items.append(UIMenu(options: .displayInline, children: [
                touchAction(title: "查看与结束", image: icon("list.bullet")) { _ in manage() },
                touchAction(title: "去终端", image: icon("terminal")) { _ in openTerminal() }
            ]))
        }
        return DockRow(symbol: agents > 0 ? "person.2" : "terminal", title: parts.joined(separator: " · "), menu: items)
    }
}

/// 输入框上方的命令候选：打 `/` 就列出，接着输入便筛选，点一下填入。
@MainActor
final class CommandSuggest: UIScrollView {
    typealias Command = HarnessInput.Command
    private static let rowHeight: CGFloat = 40
    private weak var page: ConversationPage?
    private let plain: Bool
    private let load: () async throws -> [Command]
    private let list = UIStackView()
    private var height: NSLayoutConstraint!
    private var known: [Command] = []
    private var loading: Task<Void, Never>?
    private var shown: [String] = []

    init(page: ConversationPage, plain: Bool, load: @escaping () async throws -> [Command]) {
        self.page = page
        self.plain = plain
        self.load = load
        super.init(frame: .zero)
        isHidden = true
        list.axis = .vertical
        list.translatesAutoresizingMaskIntoConstraints = false
        addSubview(list)
        height = heightAnchor.constraint(equalToConstant: 0)
        height.priority = .defaultHigh
        NSLayoutConstraint.activate([
            height,
            list.leadingAnchor.constraint(equalTo: contentLayoutGuide.leadingAnchor), list.trailingAnchor.constraint(equalTo: contentLayoutGuide.trailingAnchor),
            list.topAnchor.constraint(equalTo: contentLayoutGuide.topAnchor), list.bottomAnchor.constraint(equalTo: contentLayoutGuide.bottomAnchor),
            list.widthAnchor.constraint(equalTo: frameLayoutGuide.widthAnchor)
        ])
    }
    required init?(coder: NSCoder) { nil }

    /// 与桌面 `matchCcCommands` 同一规则。`/` 开头：名字或说明里含有输入的都列出，以它开头的在前；
    /// 不带斜杠：命令名的前三个字母起，或说明开头的两个汉字起，最多三条。已写全的不再提示。
    static func match(_ commands: [Command], _ draft: String, plain: Bool) -> [Command] {
        let text = draft.lowercased()
        guard let first = text.first, !text.contains(where: \.isWhitespace) else { return [] }
        let name = { (item: Command) in item.title.lowercased().trimmingCharacters(in: CharacterSet(charactersIn: "/$")) }
        if "/／$＄".contains(first) {
            let word = String(text.dropFirst())
            if word.isEmpty { return commands }
            if "/$".contains(first), commands.contains(where: { name($0) == word }) { return [] }
            let starts = commands.filter { name($0).hasPrefix(word) }
            let inside = commands.filter { !name($0).hasPrefix(word) && name($0).contains(word) }
            let described = commands.filter { !name($0).contains(word) && $0.detail.lowercased().contains(word) }
            return Array((starts + inside + described).prefix(40))
        }
        guard plain else { return [] }
        if text.allSatisfy({ $0.isASCII && ($0.isLetter || $0 == "-") }) {
            return text.count < 3 ? [] : Array(commands.filter { name($0).hasPrefix(text) }.prefix(3))
        }
        return text.count < 2 ? [] : Array(commands.filter { $0.detail.hasPrefix(text) }.prefix(3))
    }

    func update() {
        guard let field = page?.field, field.isFirstResponder, var draft = field.text else { show([]); return }
        // 中文键盘里字母先以拼音形式出现，字母间夹着空格，也按已输入的命令筛选。
        if field.markedTextRange != nil {
            guard let first = draft.first, "/／$＄".contains(first) else { return }
            draft.removeAll { $0.isWhitespace || $0 == "'" || $0 == "’" }
        }
        if known.isEmpty, !draft.isEmpty { fetch() }
        show(Self.match(known, draft, plain: plain))
    }

    private func fetch() {
        guard loading == nil else { return }
        loading = Task { [weak self, load] in
            let next = try? await load()
            guard let self else { return }
            loading = nil
            guard let next, !next.isEmpty else { return }
            known = next
            update()
        }
    }

    private func show(_ commands: [Command]) {
        let ids = commands.map(\.insert)
        guard ids != shown else { return }
        shown = ids
        list.arrangedSubviews.forEach { $0.removeFromSuperview() }
        commands.forEach { list.addArrangedSubview(row($0)) }
        // 多出的半行提示还能往下翻
        height.constant = min(CGFloat(commands.count), 5.5) * Self.rowHeight
        if let page { height.constant = min(height.constant, max(Self.rowHeight * 2.5, page.view.bounds.height * 0.3)) }
        contentOffset = .zero
        isHidden = commands.isEmpty
        if !commands.isEmpty { flashScrollIndicators() }
    }

    private func row(_ command: Command) -> UIButton {
        var title = AttributedString(command.title)
        title.font = UIFontMetrics(forTextStyle: .subheadline).scaledFont(for: .monospacedSystemFont(ofSize: 15, weight: .semibold), maximumPointSize: 19)
        title.foregroundColor = .label
        var detail = AttributedString("  " + command.detail)
        detail.font = UIFontMetrics(forTextStyle: .footnote).scaledFont(for: .systemFont(ofSize: 13), maximumPointSize: 16)
        detail.foregroundColor = .secondaryLabel
        var config = UIButton.Configuration.plain()
        config.attributedTitle = title + detail
        config.titleLineBreakMode = .byTruncatingTail
        config.contentInsets = .init(top: 0, leading: 10, bottom: 0, trailing: 10)
        let button = UIButton(configuration: config)
        button.contentHorizontalAlignment = .leading
        button.accessibilityLabel = command.title
        button.accessibilityHint = command.detail
        button.heightAnchor.constraint(equalToConstant: Self.rowHeight).isActive = true
        button.addAction(touchAction(.selection) { [weak self] _ in self?.pick(command) }, for: .touchUpInside)
        return button
    }

    /// 候选只在整段草稿就是命令时出现，直接换掉。
    private func pick(_ command: Command) {
        guard let page else { return }
        page.field.unmarkText()
        page.field.text = command.insert
        page.textViewDidChange(page.field)
        show([])
    }
}
