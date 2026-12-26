import UIKit

/// 工程文件清单（遵循 .gitignore，由电脑列出）：文件页与输入框 `@` 共用，半分钟内不重复读取。
@MainActor
enum ProjectFiles {
    struct Listing {
        let paths: [String]
        let lowered: [String]
        let truncated: Bool
        let at: Date
    }
    private static var owner = ""
    private static var kept: [String: Listing] = [:]

    static func load(_ relay: HarnessRelay, _ directory: String, fresh: Bool = false) async throws -> Listing {
        let current = "\(relay.api.generation)|\(relay.api.device ?? "")"
        if owner != current { owner = current; kept.removeAll() }
        if !fresh, let known = kept[directory], Date().timeIntervalSince(known.at) < 30 { return known }
        let data = try await relay.call(RelayScope(vendor: "coda", directory: directory, sessionId: ""), .files)
        try relay.api.validate()
        let paths = data["files"] as? [String] ?? []
        let listing = Listing(paths: paths, lowered: paths.map { $0.lowercased() }, truncated: data.flag("truncated"), at: Date())
        if owner == current { kept = [directory: listing] }
        return listing
    }

    /// 与桌面 `fileIndex.ts` 同一排序：文件名全等、开头、包含，再到路径包含；多个词须全部命中，同级短路径在前。
    nonisolated static func match(_ listing: Listing, _ query: String, limit: Int) -> [String] {
        let tokens = query.lowercased().split(whereSeparator: \.isWhitespace).map(String.init)
        var found: [(rank: Int, length: Int, index: Int)] = []
        for (index, path) in listing.lowered.enumerated() {
            var rank = 0
            if tokens.isEmpty { rank = path.utf8.reduce(0) { $0 + ($1 == 47 ? 1 : 0) } }
            for token in tokens {
                guard path.contains(token) else { rank = -1; break }
                let name = path[(path.lastIndex(of: "/").map(path.index(after:)) ?? path.startIndex)...]
                rank += name == token ? 0 : name.hasPrefix(token) ? 1 : name.contains(token) ? 2 : 3
            }
            if rank >= 0 { found.append((rank, tokens.isEmpty ? 0 : path.count, index)) }
        }
        found.sort { ($0.rank, $0.length, $0.index) < ($1.rank, $1.length, $1.index) }
        return found.prefix(limit).map { listing.paths[$0.index] }
    }

    /// 写进消息的引用文字，路径含空格时加引号。
    nonisolated static func mention(_ path: String) -> String {
        path.contains(where: \.isWhitespace) ? "@\"\(path)\"" : "@\(path)"
    }
}

/// 按目录浏览与搜索工程文件，点开只读预览。`insert` 来自对话页：把文件引用进输入框。
final class FilesPage: ListPage, UISearchResultsUpdating {
    private let relay: HarnessRelay
    private let directory: String
    private let folder: String
    private let insert: ((String) -> Void)?
    private var listing: ProjectFiles.Listing?
    private var term = ""
    private var searching: Task<Void, Never>?
    private let search = UISearchController(searchResultsController: nil)

    init(_ relay: HarnessRelay, directory: String, folder: String = "", insert: ((String) -> Void)? = nil) {
        self.relay = relay
        self.directory = directory
        self.folder = folder
        self.insert = insert
        super.init(folder.isEmpty ? "文件" : (folder as NSString).lastPathComponent, empty: "没有文件")
        source = { [weak self] in
            guard let self else { return [] }
            listing = try await ProjectFiles.load(relay, directory, fresh: self.refreshControl?.isRefreshing == true)
            return build()
        }
        guard folder.isEmpty else { return }
        search.searchResultsUpdater = self
        search.obscuresBackgroundDuringPresentation = false
        search.searchBar.placeholder = "搜索文件"
        navigationItem.searchController = search
        navigationItem.preferredSearchBarPlacement = .stacked
        navigationItem.hidesSearchBarWhenScrolling = false
    }
    required init?(coder: NSCoder) { nil }
    deinit { searching?.cancel() }

    func updateSearchResults(for searchController: UISearchController) {
        let next = searchController.searchBar.text?.trimmed ?? ""
        guard next != term else { return }
        term = next
        searching?.cancel()
        guard let listing else { return }
        if next.isEmpty { sections = build(); return }
        searching = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(120))
            guard !Task.isCancelled else { return }
            let paths = await Task.detached { ProjectFiles.match(listing, next, limit: 100) }.value
            guard !Task.isCancelled, let self else { return }
            sections = [Section("", paths.map { self.file($0, detail: ($0 as NSString).deletingLastPathComponent) })]
        }
    }

    private func build() -> [Section] {
        guard let listing else { return [] }
        let prefix = folder.isEmpty ? "" : folder + "/"
        var folders = Set<String>(), files: [String] = []
        for path in listing.paths where path.hasPrefix(prefix) {
            let rest = path.dropFirst(prefix.count)
            if let slash = rest.firstIndex(of: "/") { folders.insert(String(rest[..<slash])) } else { files.append(path) }
        }
        let order: (String, String) -> Bool = { $0.localizedStandardCompare($1) == .orderedAscending }
        let rows = folders.sorted(by: order).map { name in
            Item(name, "", symbol: "folder", id: prefix + name + "/") { [weak self] in
                guard let self else { return }
                push(FilesPage(relay, directory: directory, folder: prefix + name, insert: insert))
            }
        } + files.sorted(by: order).map { file($0) }
        return [Section("", rows, footer: listing.truncated && folder.isEmpty ? "文件太多，只列出一部分。" : nil)]
    }

    private func file(_ path: String, detail: String = "") -> Item {
        Item((path as NSString).lastPathComponent, detail, symbol: "doc", id: path, accessory: UITableViewCell.AccessoryType.none) { [weak self] in
            self?.open(path)
        }
    }

    private func open(_ path: String) {
        performTask { [weak self] in
            guard let self else { return }
            let scope = RelayScope(vendor: "coda", directory: directory, sessionId: "")
            guard let bytes = Data(base64Encoded: try await relay.call(scope, .file, ["path": path]).text("data")) else {
                throw ServiceError("无法读取这个文件")
            }
            let page = try await Preview.make(bytes, name: (path as NSString).lastPathComponent)
            guard viewIfLoaded?.window != nil, presentedViewController == nil else { return }
            present(page, animated: true)
        }
    }

    private func path(at indexPath: IndexPath) -> String? {
        guard sections.indices.contains(indexPath.section), sections[indexPath.section].items.indices.contains(indexPath.row) else { return nil }
        let id = sections[indexPath.section].items[indexPath.row].id
        return id.hasSuffix("/") ? nil : id
    }

    override func tableView(_ tableView: UITableView,
                            trailingSwipeActionsConfigurationForRowAt indexPath: IndexPath) -> UISwipeActionsConfiguration? {
        guard let insert, let path = path(at: indexPath) else { return nil }
        let action = UIContextualAction(style: .normal, title: "引用") { _, _, done in
            TouchFeedback.play(.selection)
            insert(path)
            done(true)
        }
        action.image = icon("at")
        action.backgroundColor = .systemBlue
        return UISwipeActionsConfiguration(actions: [action])
    }

    override func tableView(_ tableView: UITableView, contextMenuConfigurationForRowAt indexPath: IndexPath,
                            point: CGPoint) -> UIContextMenuConfiguration? {
        guard let path = path(at: indexPath) else { return nil }
        return UIContextMenuConfiguration(identifier: nil, previewProvider: nil) { [insert] _ in
            var items = [touchAction(.success, title: "复制路径", image: icon("doc.on.doc")) { _ in UIPasteboard.general.string = path }]
            if let insert { items.insert(touchAction(title: "引用到对话", image: icon("at")) { _ in insert(path) }, at: 0) }
            return UIMenu(children: items)
        }
    }
}

/// 输入框上方的 `@` 候选。正文照常输入，点选后把「@筛选词」换成引用。
@MainActor
final class FileSuggest: UIStackView {
    private let relay: HarnessRelay
    private let directory: String
    private weak var page: ConversationPage?
    private var task: Task<Void, Never>?
    private var term: String?
    /// 前面紧挨英文、数字或 `/` 时不算引用（邮箱、网址等），与桌面一致。
    private static let pattern = try? NSRegularExpression(pattern: #"(?:^|[^A-Za-z0-9_@/])@([^\s@]*)$"#)

    init(_ relay: HarnessRelay, directory: String, page: ConversationPage) {
        self.relay = relay
        self.directory = directory
        self.page = page
        super.init(frame: .zero)
        axis = .vertical
        isHidden = true
    }
    required init(coder: NSCoder) { fatalError("未使用") }

    private var typed: (range: NSRange, term: String)? {
        guard let field = page?.field, field.isFirstResponder, field.markedTextRange == nil, field.selectedRange.length == 0 else { return nil }
        let text = (field.text as NSString).substring(to: field.selectedRange.location) as NSString
        guard let found = Self.pattern?.firstMatch(in: text as String, range: NSRange(location: 0, length: text.length)) else { return nil }
        let word = found.range(at: 1)
        return (NSRange(location: word.location - 1, length: word.length + 1), text.substring(with: word))
    }

    func update() {
        // 拼音还没上屏时保持现状。
        if page?.field.markedTextRange != nil { return }
        guard let word = typed?.term else { close(); return }
        guard word != term else { return }
        term = word
        task?.cancel()
        task = Task { [weak self, relay, directory] in
            guard let listing = try? await ProjectFiles.load(relay, directory), !Task.isCancelled else { return }
            let paths = await Task.detached { ProjectFiles.match(listing, word, limit: 5) }.value
            guard !Task.isCancelled else { return }
            self?.show(paths)
        }
    }

    func close() {
        task?.cancel()
        term = nil
        show([])
    }

    private func show(_ paths: [String]) {
        arrangedSubviews.forEach { $0.removeFromSuperview() }
        for path in paths {
            var config = UIButton.Configuration.plain()
            config.image = icon("doc")
            config.preferredSymbolConfigurationForImage = .init(pointSize: 13, weight: .medium)
            config.imagePadding = 8
            config.title = (path as NSString).lastPathComponent
            config.subtitle = (path as NSString).deletingLastPathComponent.nilIfEmpty
            config.titleLineBreakMode = .byTruncatingMiddle
            config.subtitleLineBreakMode = .byTruncatingHead
            config.baseForegroundColor = .label
            config.contentInsets = .init(top: 6, leading: 6, bottom: 6, trailing: 6)
            let row = UIButton(configuration: config, primaryAction: nil)
            row.contentHorizontalAlignment = .leading
            row.heightAnchor.constraint(greaterThanOrEqualToConstant: 44).isActive = true
            row.addAction(touchAction(.selection) { [weak self] _ in self?.pick(path) }, for: .touchUpInside)
            addArrangedSubview(row)
        }
        isHidden = paths.isEmpty
    }

    private func pick(_ path: String) {
        guard let field = page?.field, let range = typed?.range, let target = field.textRange(range) else { return }
        field.replace(target, withText: ProjectFiles.mention(path) + " ")
        close()
    }
}

private extension UITextView {
    func textRange(_ range: NSRange) -> UITextRange? {
        guard let start = position(from: beginningOfDocument, offset: range.location),
              let end = position(from: start, offset: range.length) else { return nil }
        return textRange(from: start, to: end)
    }
}
