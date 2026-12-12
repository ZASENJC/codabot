import UIKit
import SafariServices

final class NewsPage: ListPage {
    private let api: API
    private var filter: [String: String] = [:]
    private var channels: [Record] = []
    private var articles: [Record] = []
    private var editions: [Record] = []
    private var nextCursor: String?
    private var filterName = "最新资讯"

    init(_ api: API) {
        self.api = api
        super.init("News", empty: "当前没有文章")
        navigationItem.rightBarButtonItems = [
            buttonItem("line.3.horizontal.decrease", "切换频道") { [weak self] in self?.pickChannel() },
            buttonItem("arrow.clockwise", "更新资讯") { [weak self] in self?.refreshSources() }
        ]
        source = { [weak self] in
            guard let self else { return [] }
            let bootstrap = try await api.json(.newsBootstrap)
            let feed = try await api.json(.newsFeed, query: filter)
            channels = bootstrap.rows("channels").filter { $0.flag("enabled") }
            editions = bootstrap.rows("editionHistory")
            let latest = bootstrap.object("latestEdition")
            if !latest.isEmpty && !editions.contains(where: { $0.text("id") == latest.text("id") }) {
                editions.insert(latest, at: 0)
            }
            articles = feed.rows("items")
            nextCursor = feed.text("nextCursor").nilIfEmpty
            return display()
        }
    }
    required init?(coder: NSCoder) { nil }

    private func display() -> [Section] {
        var result: [Section] = []
        if filter.isEmpty, let edition = editions.first {
            var rows = [Item(edition.text("title", "最新刊物"), edition.text("intro"), symbol: "newspaper.fill") { [weak self] in self?.openEdition(edition) }]
            if editions.count > 1 {
                rows.append(Item("往期刊物", symbol: "books.vertical") { [weak self] in
                    guard let self else { return }
                    choose("往期刊物", rows: editions.map { Item($0.text("title"), $0.text("intro"), id: $0.text("id")) }) { [weak self] selection in
                        if let issue = self?.editions.first(where: { $0.text("id") == selection.first }) { self?.openEdition(issue) }
                    }
                })
            }
            result.append(Section("刊物", rows))
        }
        if !articles.isEmpty {
            var rows = articles.map { item($0, owner: self) }
            if let nextCursor {
                rows.append(Item("加载更多", symbol: "chevron.down") { [weak self] in self?.more(nextCursor) })
            }
            result.append(Section(filterName, rows))
        }
        return result
    }

    private func pickChannel() {
        let choices = [Item("最新资讯", id: "all"), Item("收藏", symbol: "bookmark", id: "bookmarkedOnly"),
                       Item("稍后读", symbol: "clock", id: "readLaterOnly"), Item("未读", id: "unreadOnly")] +
            channels.map { Item($0.text("name"), $0.text("description"), id: $0.text("id")) }
        choose("栏目", rows: choices) { [weak self] ids in
            guard let self, let id = ids.first else { return }
            filterName = choices.first { $0.id == id }?.title ?? "最新资讯"
            filter = id == "all" ? [:] : id.hasSuffix("Only") ? [id: "true"] : ["channel": id]
            reload()
        }
    }

    private func refreshSources() {
        performTask { [self] in
            let value = try await api.json(.newsRefresh, ["scope": "all"])
            if let reason = value.rows("errors").first?.text("message") { showError(ServiceError(reason)) }
            reload()
        }
    }

    private func more(_ cursor: String) {
        nextCursor = nil
        let base = filter
        performTask { [self] in
            var query = base
            query["cursor"] = cursor
            let result = try await api.json(.newsFeed, query: query)
            guard filter == base, nextCursor == nil else { return }
            let known = Set(articles.map { $0.text("id") })
            articles += result.rows("items").filter { !known.contains($0.text("id")) }
            nextCursor = result.text("nextCursor").nilIfEmpty
            sections = display()
        }
    }

    private func openEdition(_ issue: Record) {
        let page = ListPage(issue.text("title"), empty: "本期没有文章")
        page.source = { [weak self, weak page] in
            guard let self, let page else { return [] }
            let data = try await api.json(.newsEditions(issue.text("id")))
            return data.rows("sections").map { section in
                Section(section.text("title"), section.rows("items").map { self.item($0, owner: page) })
            }
        }
        push(page)
    }

    private func item(_ row: Record, owner: ListPage) -> Item {
        let title = row.text("zhTitle", row.text("originalTitle"))
        let summary = [row.text("sourceName"), row.text("oneLiner", row.text("summary"))].filter { !$0.isEmpty }.joined(separator: " · ")
        return Item(title, summary, symbol: row.number("bookmarkedAt") > 0 ? "bookmark.fill" : nil) { [weak self, weak owner] in
            guard let self, let owner else { return }
            let article = ArticlePage(api: api, item: row, title: title)
            article.onChange = { [weak self, weak owner] in
                owner?.reload()
                if owner !== self { self?.reload() }
            }
            owner.push(article)
        }
    }
}

private final class ArticlePage: TextPage {
    private let api: API
    private var article: Record
    private let headline: String
    private var articleId: String { article.text("id") }
    var onChange: (() -> Void)?
    private var pending = false
    private var loading: Task<Void, Never>?

    init(api: API, item: Record, title: String) {
        self.api = api
        self.article = item
        self.headline = title
        super.init(item.text("sourceName", "News"), text: title + "\n\n" + item.text("summary"))
    }
    required init?(coder: NSCoder) { nil }
    deinit { loading?.cancel() }

    override func viewDidLoad() {
        super.viewDidLoad()
        actions()
        loading = performTask { [weak self, api, articleId] in
            let data = try await api.json(.newsItemsArticle(articleId))
            guard let self else { return }
            let text = data.text("cleanMarkdown", data.text("plainExcerpt", data.text("fallbackReason", article.text("summary"))))
            editor.attributedText = ("**" + headline + "**\n\n" + text).renderedMarkdown(font: .preferredFont(forTextStyle: .body))
            if article.number("readAt") == 0 { try await update("read", true) }
        }
    }

    private func actions() {
        let saved = article.number("bookmarkedAt") > 0
        let later = article.number("readLaterAt") > 0
        let menu = UIMenu(children: [
            UIAction(title: later ? "移出稍后读" : "稍后读", image: icon("clock")) { [weak self] _ in self?.toggle("readLater", !later) },
            UIAction(title: "打开原文", image: icon("safari")) { [weak self] _ in
                guard let self, let url = URL(string: article.text("url")), ["http", "https"].contains(url.scheme?.lowercased() ?? "") else { return }
                present(SFSafariViewController(url: url), animated: true)
            }
        ])
        navigationItem.rightBarButtonItems = [
            UIBarButtonItem(image: icon("ellipsis"), menu: menu),
            buttonItem(saved ? "bookmark.fill" : "bookmark", saved ? "取消收藏" : "收藏") { [weak self] in self?.toggle("bookmarked", !saved) },
            buttonItem("sparkles", "AI 伴读") { [weak self] in self?.commentary() }
        ]
    }

    private func toggle(_ key: String, _ value: Bool) {
        guard !pending else { return }
        pending = true
        performTask { [self] in
            defer { pending = false }
            try await update(key, value)
        }
    }
    private func update(_ key: String, _ value: Bool) async throws {
        var update = ClientReadState()
        switch key {
        case "read": update.read = value
        case "bookmarked": update.bookmarked = value
        case "readLater": update.readLater = value
        default: throw ServiceError("不支持的阅读状态")
        }
        let data = try await api.json(.newsItemsReadState(articleId), update.fields())
        article[key + "At"] = data[key + "At"]
        actions()
        onChange?()
    }

    private func commentary() {
        let rows = [Item("深度解读", id: "deep"), Item("轻松聊聊", id: "gossip"), Item("犀利点评", id: "roast")]
        choose("AI 伴读 · 可能使用模型额度", rows: rows) { [weak self] selection in
            guard let self, let tone = selection.first else { return }
            performTask { [self] in
                let models = try await self.api.models()
                guard !models.isEmpty else { throw ServiceError("电脑账号当前没有可用模型") }
                self.choose("选择模型", rows: models.map { Item($0.label, $0.providerLabel, id: $0.modelId) }) { [weak self] ids in
                    guard let self, let model = ids.first else { return }
                    let page = TextPage("AI 伴读", text: "")
                    self.sheet(page)
                    let task = page.performTask { [weak page, api = self.api, articleId = self.articleId] in
                        var content = ""
                        var done = false
                        try await api.stream(.newsItemsCommentary(articleId), NewsCompanion(modelId: model, kind: "commentary", tone: tone).fields()) { e in
                            switch e.text("type") {
                            case "delta": content += e.text("delta")
                            case "done": content = e.text("content", content); done = true
                            case "error": throw ServiceError(e.text("message", "伴读失败"))
                            default: return
                            }
                            page?.editor.text = content
                        }
                        if !done { throw ServiceError("伴读中断，未自动重试") }
                        page?.editor.attributedText = content.renderedMarkdown(font: .preferredFont(forTextStyle: .body))
                    }
                    page.close = { task.cancel() }
                }
            }
        }
    }
}
