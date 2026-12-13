import UIKit

/// 搜索本页已经取得的文字和文件名。列表项不保留附件内容、工具输入或许可卡片。
final class ChatFindPage: UITableViewController, UISearchResultsUpdating {
    struct Entry {
        let id: String
        let source: String
        let sender: String
        let text: String
    }
    private let search = UISearchController(searchResultsController: nil)
    private let entries: [Entry]
    private let filters: [(String, String)]
    private var results: [Entry] = []
    private var query = ""
    private var source = "all"
    private let locate: (String) -> Void
    private let matching: String.CompareOptions = [.caseInsensitive, .diacriticInsensitive, .widthInsensitive]

    init(lines: [Line], room: Bool, locate: @escaping (String) -> Void) {
        self.locate = locate
        let channels = room ? [("member", "群成员")] : [
            ("codacli", "Coda"), ("codex", "Codex"), ("codexCoda", "Codex · Coda 模型"), ("agy", "Antigravity")
        ]
        filters = [("all", "全部消息"), ("user", "我的消息"), ("file", "附件")] + channels
        let names = Dictionary(uniqueKeysWithValues: channels)
        entries = lines.reversed().compactMap { line -> Entry? in
            guard line.question == nil, !line.text.trimmed.isEmpty else { return nil }
            let key: String
            let author: String
            switch line.role {
            case "user": key = "user"; author = "我"
            case "assistant", "text":
                key = room ? "member" : line.kernel ?? "codacli"
                author = line.name.nilIfEmpty ?? names[key] ?? "Coda"
            case "file": key = "file"; author = "附件"
            default: return nil
            }
            return Entry(id: line.id, source: key, sender: author, text: line.text)
        }
        super.init(style: .insetGrouped)
        title = "查找对话"
    }

    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        search.searchResultsUpdater = self
        search.obscuresBackgroundDuringPresentation = false
        search.hidesNavigationBarDuringPresentation = false
        search.searchBar.placeholder = "查找消息或附件"
        search.searchBar.autocorrectionType = .no
        search.searchBar.searchTextField.autocapitalizationType = .none
        navigationItem.searchController = search
        navigationItem.hidesSearchBarWhenScrolling = false
        definesPresentationContext = true
        tableView.keyboardDismissMode = .interactive
        tableView.register(UITableViewCell.self, forCellReuseIdentifier: "match")
        updateFilter()
        reload()
    }

    private func updateFilter() {
        let menu = UIMenu(title: "消息来源", options: .singleSelection, children: filters.map { key, name in
            touchAction(.selection, title: name, state: source == key ? .on : .off) { [weak self] _ in
                guard let self else { return }
                source = key
                updateFilter()
                reload()
            }
        })
        let symbol = source == "all" ? "line.3.horizontal.decrease.circle" : "line.3.horizontal.decrease.circle.fill"
        let button = UIBarButtonItem(image: icon(symbol), menu: menu)
        button.accessibilityLabel = "筛选消息来源"
        button.accessibilityValue = filters.first { $0.0 == source }?.1
        navigationItem.rightBarButtonItem = button
    }

    func updateSearchResults(for searchController: UISearchController) { reload() }

    private func reload() {
        let term = search.searchBar.text?.trimmed ?? ""
        query = String(term.prefix(200))
        results = entries.filter { item in
            (source == "all" || item.source == source) &&
                (query.isEmpty || item.text.range(of: query, options: matching) != nil)
        }
        if results.isEmpty {
            var empty = UIContentUnavailableConfiguration.search()
            empty.text = "没有匹配的消息"
            empty.secondaryText = "换个关键词或调整消息来源"
            contentUnavailableConfiguration = empty
        } else {
            contentUnavailableConfiguration = nil
        }
        tableView.reloadData()
        tableView.setContentOffset(CGPoint(x: 0, y: -tableView.adjustedContentInset.top), animated: false)
    }

    override func tableView(_ tableView: UITableView, titleForHeaderInSection section: Int) -> String? {
        guard !results.isEmpty else { return nil }
        return (filters.first { $0.0 == source }?.1 ?? "") + " · \(results.count) 条"
    }

    override func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int { results.count }

    private func excerpt(_ text: String) -> NSAttributedString {
        guard !query.isEmpty, let match = text.range(of: query, options: matching) else {
            return NSAttributedString(string: String(text.prefix(140)))
        }
        let prefix = text[..<match.lowerBound].suffix(14)
        let suffix = text[match.upperBound...].prefix(110)
        let output = NSMutableAttributedString(string: (prefix.startIndex != text.startIndex ? "…" : "") + String(prefix))
        output.append(NSAttributedString(string: String(text[match]), attributes: [
            .foregroundColor: view.tintColor ?? UIColor.systemBlue,
            .font: UIFont.preferredFont(forTextStyle: .headline)
        ]))
        output.append(NSAttributedString(string: String(suffix)))
        return output
    }

    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = tableView.dequeueReusableCell(withIdentifier: "match", for: indexPath)
        let entry = results[indexPath.row]
        var config = cell.defaultContentConfiguration()
        config.text = entry.sender
        config.textProperties.font = .preferredFont(forTextStyle: .subheadline)
        config.textProperties.color = .secondaryLabel
        config.secondaryAttributedText = excerpt(entry.text)
        config.secondaryTextProperties.font = .preferredFont(forTextStyle: .body)
        config.secondaryTextProperties.color = .label
        config.secondaryTextProperties.numberOfLines = 3
        config.image = icon(entry.source == "file" ? "paperclip" : entry.source == "user" ? "person" : "text.bubble")
        cell.contentConfiguration = config
        cell.accessoryType = .disclosureIndicator
        cell.accessibilityHint = "在原对话中定位"
        return cell
    }

    override func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        guard results.indices.contains(indexPath.row) else { return }
        TouchFeedback.play(.selection)
        let id = results[indexPath.row].id
        navigationController?.presentingViewController?.dismiss(animated: true) { [locate] in locate(id) }
    }
}
