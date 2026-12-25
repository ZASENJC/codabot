import UIKit

/// 当前账号能否使用 Coda 搜索，以及每次所需积分。
struct CodaSearch {
    /// 搜索失败且没在用 Coda 搜索时，工具错误里带这句。与 `builtinTools/webSearch.rs` 的 `codaOffer` 保持一致。
    static let offer = "可改用 Coda 搜索（按次扣积分）"
    let provider: String
    let state: String
    let price: String?

    static func load() async throws -> CodaSearch {
        let config = try await API().json(.desktopWebSearch, query: ["coda": "1"])
        let coda = config.object("coda")
        return CodaSearch(provider: config.text("provider"), state: coda.text("state", "unknown"), price: coda.text("price").nilIfEmpty)
    }

    static func select() async throws { _ = try await API().json(.desktopWebSearchSave, ["provider": "coda"]) }

    var hint: String {
        switch state {
        case "available": (price.map { "每次 \($0) 积分" } ?? "按次扣积分") + "，失败或没有结果不扣。"
        case "signedOut": "登录 Coda 账号后可用，按次扣积分。"
        case "siteAccount": "合作站点账号暂不支持。"
        case "notConfigured": "暂未开放。"
        default: "暂时查不到价格，请检查网络。"
        }
    }
}

/// 本机 Coda 的联网搜索设置，选项与桌面一致。密钥只写不读，留空沿用已保存的。
final class SearchEditor: UITableViewController, UITextFieldDelegate, UIAdaptivePresentationControllerDelegate {
    private enum Row { case service, secret, address, test, depth, count, timeout, exclude, remove }

    private let config: Record
    private let secret = UITextField()
    private let address = UITextField()
    private let exclude = UITextField()
    private let service = UIButton(type: .system)
    private let depth = UIButton(type: .system)
    private let count = UIButton(type: .system)
    private let timeout = UIButton(type: .system)
    private var provider: String
    private var searchDepth: String
    private var maxResults: Int
    private var seconds: Int
    private var keys: [String: String] = [:]
    private var result: (ok: Bool, detail: String)?
    private var probe: Task<Void, Never>?
    private var coda: CodaSearch?
    private var quote: Task<Void, Never>?
    private var quoteText = "正在查询价格…"
    private var testing = false
    private var dirty = false
    private var saving = false

    private var secretName: String? { ["antigravity": "apiKey", "tavily": "tavilyApiKey"][provider] }
    private func hasSaved(_ name: String) -> Bool { config.flag(name == "apiKey" ? "hasApiKey" : "hasTavilyApiKey") }
    private var groups: [[Row]] {
        var first: [Row] = [.service]
        if secretName != nil { first.append(.secret) }
        if provider == "tavily" { first.append(.address) }
        // Coda 搜索按次扣积分，不提供测试；等待时间固定。
        if provider != "coda" { first.append(.test) }
        var list = [first, provider == "tavily" ? [.depth, .count, .timeout, .exclude] : provider == "coda" ? [.count, .exclude] : [.count, .timeout, .exclude]]
        if let secretName, hasSaved(secretName) { list.append([.remove]) }
        return list
    }

    init(_ config: Record) {
        self.config = config
        provider = config.text("provider", "duckduckgo")
        searchDepth = config.text("defaultDepth", "basic")
        maxResults = (config["maxResults"] as? NSNumber)?.intValue ?? 8
        seconds = max(1, ((config["timeoutMs"] as? NSNumber)?.intValue ?? 30000) / 1000)
        super.init(style: .insetGrouped)
        title = "联网搜索"
        navigationItem.leftBarButtonItem = UIBarButtonItem(systemItem: .close, primaryAction: touchAction { [weak self] _ in self?.close() })
    }
    required init?(coder: NSCoder) { nil }
    deinit { probe?.cancel(); quote?.cancel() }

    override func viewDidLoad() {
        super.viewDidLoad()
        tableView.keyboardDismissMode = .interactive
        tableView.rowHeight = UITableView.automaticDimension
        tableView.estimatedRowHeight = 54
        let save = UIBarButtonItem(image: icon("checkmark"), primaryAction: touchAction(title: "保存") { [weak self] _ in self?.save() })
        save.style = .prominent
        save.tintColor = .systemBlue
        save.accessibilityLabel = "保存搜索设置"
        navigationItem.rightBarButtonItem = save
        navigationController?.presentationController?.delegate = self
        for (field, text) in [(secret, "必填"), (address, "https://api.tavily.com"), (exclude, "example.com，用逗号分隔")] {
            field.placeholder = text
            field.font = .preferredFont(forTextStyle: .body)
            field.adjustsFontForContentSizeCategory = true
            field.autocorrectionType = .no
            field.autocapitalizationType = .none
            field.smartDashesType = .no
            field.smartQuotesType = .no
            field.spellCheckingType = .no
            field.clearButtonMode = .whileEditing
            field.returnKeyType = .done
            field.delegate = self
            field.addTarget(self, action: #selector(typed), for: .editingChanged)
        }
        secret.isSecureTextEntry = true
        address.keyboardType = .URL
        address.text = config.text("tavilyBaseUrl")
        exclude.text = config.text("defaultExcludeDomains").replacingOccurrences(of: "\n", with: ", ")
        refresh()
    }

    private func refresh() {
        configure(service, "搜索服务", [("duckduckgo", "DuckDuckGo"), ("coda", "Coda"), ("antigravity", "DeepSeek"), ("tavily", "Tavily")], provider) { [weak self] in
            self?.provider = $0
        }
        configure(depth, "搜索深度", [("basic", "基础"), ("advanced", "深度")], searchDepth) { [weak self] in self?.searchDepth = $0 }
        configure(count, "结果数量", choices([5, 8, 10, 15, 20], maxResults, "条"), maxResults) { [weak self] in self?.maxResults = $0 }
        configure(timeout, "超时", choices([10, 20, 30, 60], seconds, "秒"), seconds) { [weak self] in self?.seconds = $0 }
        if let secretName {
            secret.text = keys[secretName]
            secret.placeholder = hasSaved(secretName) ? "已保存" : "必填"
        }
        if provider == "coda" { loadQuote() }
        tableView.reloadData()
        updateSave()
    }

    private func loadQuote() {
        guard coda == nil, quote == nil else { return }
        quote = Task { [weak self] in
            let found = (try? await CodaSearch.load()) ?? CodaSearch(provider: "", state: "unknown", price: nil)
            guard !Task.isCancelled, let self else { return }
            quote = nil
            // 查询失败的结果不留存，重新选中时再查一次。
            coda = found.state == "unknown" ? nil : found
            quoteText = found.hint
            if provider == "coda" { UIView.performWithoutAnimation { self.tableView.reloadSections([0], with: .none) } }
        }
    }

    private func choices(_ values: [Int], _ current: Int, _ unit: String) -> [(Int, String)] {
        Set(values + [current]).sorted().map { ($0, "\($0) \(unit)") }
    }

    private func configure<T: Equatable>(_ button: UIButton, _ label: String, _ options: [(T, String)], _ selected: T,
                                         change: @escaping (T) -> Void) {
        button.enableTouchMenu()
        button.contentHorizontalAlignment = .trailing
        button.tintColor = .secondaryLabel
        var style = UIButton.Configuration.plain()
        style.title = options.first { $0.0 == selected }?.1
        style.image = icon("chevron.up.chevron.down")
        style.preferredSymbolConfigurationForImage = UIImage.SymbolConfiguration(textStyle: .caption1, scale: .small)
        style.imagePlacement = .trailing
        style.imagePadding = 6
        style.contentInsets = .zero
        button.configuration = style
        button.accessibilityLabel = label
        button.accessibilityValue = style.title
        button.menu = UIMenu(children: options.map { value, title in
            UIAction(title: title, state: value == selected ? .on : .off) { [weak self] _ in
                guard let self, value != selected, !saving else { return }
                TouchFeedback.play(.selection)
                view.endEditing(true)
                change(value)
                changed()
                refresh()
            }
        })
    }

    override func numberOfSections(in tableView: UITableView) -> Int { groups.count }
    override func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int { groups[section].count }
    override func tableView(_ tableView: UITableView, titleForFooterInSection section: Int) -> String? {
        guard section == 0 else { return nil }
        if provider == "coda" { return quoteText }
        return provider == "duckduckgo" ? "免费，无需 Key。请求多时可能被限流，部分网络无法使用。" : "使用你自己的 Key，费用由服务商收取。Key 只保存在本机。"
    }
    override func tableView(_ tableView: UITableView, cellForRowAt index: IndexPath) -> UITableViewCell {
        let row = groups[index.section][index.row]
        switch row {
        case .service: return fieldCell("搜索服务", service)
        case .secret: return fieldCell("API Key", secret)
        case .address: return fieldCell("服务地址", address)
        case .depth: return fieldCell("搜索深度", depth)
        case .count: return fieldCell("结果数量", count)
        case .timeout: return fieldCell("超时", timeout)
        case .exclude: return fieldCell("排除网站", exclude)
        case .test, .remove: break
        }
        let cell = UITableViewCell(style: .default, reuseIdentifier: nil)
        var content = cell.defaultContentConfiguration()
        let tone: UIColor = row == .remove ? .systemRed : .systemBlue
        content.text = row == .remove ? "删除 API Key" : testing ? "正在测试…" : "测试连接"
        content.image = icon(row == .remove ? "trash" : "network")
        content.textProperties.color = tone
        content.imageProperties.tintColor = tone
        cell.accessibilityTraits.insert(.button)
        if row == .test, testing {
            let spinner = UIActivityIndicatorView(style: .medium)
            spinner.startAnimating()
            cell.accessoryView = spinner
        } else if row == .test, let result {
            content.image = icon(result.ok ? "checkmark.circle.fill" : "exclamationmark.circle.fill")
            content.imageProperties.tintColor = result.ok ? .systemGreen : .systemOrange
            content.secondaryText = result.detail
            content.secondaryTextProperties.numberOfLines = 0
            content.secondaryTextProperties.color = .secondaryLabel
        }
        cell.contentConfiguration = content
        return cell
    }
    override func tableView(_ tableView: UITableView, didSelectRowAt index: IndexPath) {
        tableView.deselectRow(at: index, animated: true)
        switch groups[index.section][index.row] {
        case .service: service.performPrimaryAction()
        case .secret: secret.becomeFirstResponder()
        case .address: address.becomeFirstResponder()
        case .depth: depth.performPrimaryAction()
        case .count: count.performPrimaryAction()
        case .timeout: timeout.performPrimaryAction()
        case .exclude: exclude.becomeFirstResponder()
        case .test: test()
        case .remove: removeKey()
        }
    }

    func textFieldShouldReturn(_ field: UITextField) -> Bool {
        view.endEditing(true)
        return true
    }

    @objc private func typed(_ field: UITextField) {
        if field === secret, let secretName { keys[secretName] = secret.text?.trimmed.nilIfEmpty }
        changed()
        updateSave()
    }

    /// 配置变动后旧的测试结果不再适用。只刷新测试行，不打断输入。
    private func changed() {
        dirty = true
        navigationController?.isModalInPresentation = true
        let old = testing || result != nil
        probe?.cancel()
        testing = false
        result = nil
        if old { refreshTest() }
    }

    private func refreshTest() {
        guard let row = groups[0].firstIndex(of: .test), tableView.numberOfRows(inSection: 0) == groups[0].count else { return }
        UIView.performWithoutAnimation { tableView.reloadRows(at: [IndexPath(row: row, section: 0)], with: .none) }
    }

    private var ready: Bool {
        guard let secretName else { return true }
        return keys[secretName] != nil || hasSaved(secretName)
    }

    private func updateSave() { navigationItem.rightBarButtonItem?.isEnabled = !saving && ready }

    private var input: Record {
        var body: Record = ["provider": provider, "defaultDepth": searchDepth, "maxResults": maxResults, "timeoutMs": seconds * 1000,
                            "defaultExcludeDomains": (exclude.text ?? "").replacingOccurrences(of: "，", with: ",")]
        // 清空表示改回官方地址，不能沿用之前保存的。
        body["tavilyBaseUrl"] = address.text?.trimmed.nilIfEmpty ?? "https://api.tavily.com"
        for (name, key) in keys { body[name] = key }
        return body
    }

    private func test() {
        guard !testing, !saving else { return }
        view.endEditing(true)
        guard ready else { TouchFeedback.play(.warning); secret.becomeFirstResponder(); return }
        TouchFeedback.play(.tap)
        testing = true
        result = nil
        refreshTest()
        let body = input
        probe = Task { [weak self] in
            let outcome: (ok: Bool, detail: String)
            do {
                let reply = try await API().json(.desktopWebSearchTest, body)
                let elapsed = (reply["elapsedMs"] as? NSNumber)?.intValue ?? 0
                let found = (reply["resultCount"] as? NSNumber)?.intValue ?? 0
                outcome = found > 0 ? (true, "搜索正常 · \(elapsed) ms") : (false, "已连接，但没有返回结果")
            } catch {
                // DuckDuckGo 的报错写给模型看，这里只说用户能做的事。
                let limited = (error as? ServiceError)?.status == 429
                outcome = (false, body.text("provider") != "duckduckgo" ? error.localizedDescription
                    : limited ? "被限流，请稍后再试，或改用自己的 Key" : "连接失败，请检查网络，或改用自己的 Key")
            }
            guard !Task.isCancelled, let self else { return }
            testing = false
            result = outcome
            refreshTest()
            TouchFeedback.play(outcome.ok ? .success : .error, from: self)
            UIAccessibility.post(notification: .announcement, argument: outcome.detail)
        }
    }

    private func removeKey() {
        guard let secretName else { return }
        confirm("删除 API Key？", "搜索会改用 DuckDuckGo。", button: "删除", destructive: true) { [weak self] in
            self?.persist(["provider": "duckduckgo", secretName: ""])
        }
    }
    private func save() { persist(input) }
    private func persist(_ body: Record) {
        guard !saving else { return }
        view.endEditing(true)
        probe?.cancel()
        testing = false
        saving = true
        navigationController?.isModalInPresentation = true
        tableView.isUserInteractionEnabled = false
        refreshTest()
        updateSave()
        performTask { [self] in
            defer {
                saving = false
                navigationController?.isModalInPresentation = dirty
                tableView.isUserInteractionEnabled = true
                updateSave()
            }
            _ = try await API().json(.desktopWebSearchSave, body)
            TouchFeedback.play(.success, from: self)
            dirty = false
            dismiss(animated: true)
        }
    }

    func presentationControllerDidAttemptToDismiss(_ presentationController: UIPresentationController) { close() }
    private func close() {
        guard !saving else { return }
        if dirty {
            confirm("放弃更改？", button: "放弃", destructive: true) { [weak self] in self?.dismiss(animated: true) }
        } else { dismiss(animated: true) }
    }
}
