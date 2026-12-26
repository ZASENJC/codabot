import UIKit

/// 工程的 Git 变更（对应桌面右栏「变更」页）：已暂存与未暂存分开列出，左滑或长按暂存、取消暂存、放弃，顶栏切换分支与提交（HD-D13）。
@MainActor
func gitChangesPage(_ relay: HarnessRelay, directory: String) -> UIViewController { GitPage(relay, directory: directory) }

private final class GitPage: ListPage {
    private struct Change {
        let entry: Record
        let staged: Bool
        var path: String { entry.text("path") }
        var id: String { (staged ? "staged:" : "unstaged:") + path }
    }
    private let relay: HarnessRelay
    private let scope: RelayScope
    private var changes: [String: Change] = [:]
    private var revision = ""
    private var branch = ""
    private var working = false { didSet { refreshBar() } }
    private var branchItem: UIBarButtonItem!
    private var commitItem: UIBarButtonItem!

    init(_ relay: HarnessRelay, directory: String) {
        self.relay = relay
        scope = RelayScope(vendor: "coda", directory: directory, sessionId: "")
        super.init("Git 变更", empty: "当前没有变更")
        source = { [weak self] in try await self?.load() ?? [] }
        commitItem = UIBarButtonItem(title: "提交", primaryAction: touchAction { [weak self] _ in self?.commit() })
        branchItem = buttonItem("arrow.triangle.branch", "切换分支") { [weak self] in self?.pickBranch() }
        navigationItem.rightBarButtonItems = [commitItem, branchItem]
        refreshBar()
    }
    required init?(coder: NSCoder) { nil }

    private func refreshBar() {
        commitItem.isEnabled = !working && changes.values.contains { $0.staged }
        branchItem.isEnabled = !working && !revision.isEmpty
    }

    private func load() async throws -> [Section] {
        let git = try await relay.call(scope, .gitStatus)
        guard git.flag("isRepo") else { throw ServiceError("此目录未打开 Git 仓库") }
        branch = git.text("branch")
        revision = git.text("stagedRevision", "0")
        let entries = git.rows("entries")
        let staged = entries.filter { $0.flag("staged") }.map { Change(entry: $0, staged: true) }
        let open = entries.filter { $0.flag("unstaged") || $0.flag("untracked") || $0.flag("conflicted") }
            .map { Change(entry: $0, staged: false) }
        changes = Dictionary((staged + open).map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        refreshBar()
        let track = [git.number("ahead") > 0 ? "↑\(git.number("ahead"))" : "", git.number("behind") > 0 ? "↓\(git.number("behind"))" : ""]
        navigationItem.subtitle = ([branch] + track).filter { !$0.isEmpty }.joined(separator: " ").nilIfEmpty
        return [Section("已暂存", staged.map(row)), Section("未暂存", open.map(row))]
    }

    private func row(_ change: Change) -> Item {
        let entry = change.entry
        let state = entry.flag("conflicted") ? "冲突" : entry.flag("untracked") ? "新文件" : ""
        let count = entry.flag("untracked") && entry.number("added") == 0 ? "" : entry.flag("binary") ? "二进制文件" : "+\(entry.number("added"))   −\(entry.number("removed"))"
        let name = (change.path as NSString).lastPathComponent, folder = (change.path as NSString).deletingLastPathComponent
        return Item(name, [state, count, folder].filter { !$0.isEmpty }.joined(separator: " · "), symbol: "doc", id: change.id) { [weak self] in
            self?.showDiff(change)
        }
    }

    private func showDiff(_ change: Change) {
        performTask { [weak self] in
            guard let self else { return }
            var query: Record = ["path": change.path, "scope": change.staged ? "staged" : "unstaged"]
            query["oldPath"] = change.entry.text("oldPath").nilIfEmpty
            let response = try await relay.call(scope, .gitDiff, query)
            let text = response.flag("binary") ? "二进制文件" : response.text("diff")
            push(TextPage(change.path, text: text + (response.flag("truncated") ? "\n差异已截断" : ""), code: true, diff: true))
        }
    }

    /// 与桌面相同：工程里有正在运行的本机会话时不切分支。
    private func ensureIdle() async throws {
        let rows = try await relay.call(scope, .sessions, ["since": ""]).rows("sessions")
        let busy = rows.first { $0.flag("running") && HarnessKernel(rawValue: $0.text("kernel"))?.isRemote == false }
        if let busy { throw ServiceError("「\(busy.text("title", "新对话"))」正在运行，结束后再切换分支") }
    }

    /// 做完立即重新取状态；失败（如文件又有改动）也刷新，让界面与电脑一致。
    private func write(_ action: RelayAction, _ body: Record) {
        guard !working else { return }
        working = true
        performTask { [weak self] in
            guard let self else { return }
            defer { working = false; reload() }
            if action == .gitCheckout { try await ensureIdle() }
            _ = try await relay.call(scope, action, body)
        }
    }

    private func stage(_ change: Change) { write(.gitStage, ["path": change.path]) }

    private func unstage(_ change: Change) {
        var body: Record = ["path": change.path]
        body["oldPath"] = change.entry.text("oldPath").nilIfEmpty
        write(.gitUnstage, body)
    }

    private func discard(_ change: Change) {
        let fresh = change.entry.flag("untracked")
        confirm(fresh ? "删除这个新文件？" : "放弃改动？", change.path + "\n此操作不可撤销。", button: fresh ? "删除" : "放弃", destructive: true) { [weak self] in
            self?.write(.gitDiscard, ["path": change.path, "revision": change.entry.text("revision")])
        }
    }

    private func change(at indexPath: IndexPath) -> Change? {
        guard sections.indices.contains(indexPath.section), sections[indexPath.section].items.indices.contains(indexPath.row) else { return nil }
        return changes[sections[indexPath.section].items[indexPath.row].id]
    }

    override func tableView(_ tableView: UITableView,
                            trailingSwipeActionsConfigurationForRowAt indexPath: IndexPath) -> UISwipeActionsConfiguration? {
        guard !working, let change = change(at: indexPath) else { return nil }
        func swipe(_ title: String, _ symbol: String, _ color: UIColor?, _ run: @escaping () -> Void) -> UIContextualAction {
            let action = UIContextualAction(style: .normal, title: title) { _, _, done in
                TouchFeedback.play(.selection)
                run()
                done(true)
            }
            action.image = icon(symbol)
            action.backgroundColor = color
            return action
        }
        var actions: [UIContextualAction]
        if change.staged {
            actions = [swipe("取消暂存", "minus", nil) { [weak self] in self?.unstage(change) }]
        } else {
            actions = [swipe("暂存", "plus", .systemBlue) { [weak self] in self?.stage(change) }]
            if !change.entry.flag("conflicted") {
                actions.append(swipe("放弃", "arrow.uturn.backward", .systemRed) { [weak self] in self?.discard(change) })
            }
        }
        let result = UISwipeActionsConfiguration(actions: actions)
        result.performsFirstActionWithFullSwipe = true
        return result
    }

    override func tableView(_ tableView: UITableView, contextMenuConfigurationForRowAt indexPath: IndexPath,
                            point: CGPoint) -> UIContextMenuConfiguration? {
        guard !working, let change = change(at: indexPath) else { return nil }
        return UIContextMenuConfiguration(identifier: nil, previewProvider: nil) { [weak self] _ in
            if change.staged {
                return UIMenu(children: [touchAction(title: "取消暂存", image: icon("minus")) { _ in self?.unstage(change) }])
            }
            var items = [touchAction(title: "暂存", image: icon("plus")) { _ in self?.stage(change) }]
            if !change.entry.flag("conflicted") {
                items.append(touchAction(title: "放弃改动", image: icon("arrow.uturn.backward"), attributes: .destructive) { _ in self?.discard(change) })
            }
            return UIMenu(children: items)
        }
    }

    /// 只提交已暂存的内容；电脑按 `stagedRevision` 核对，期间暂存区变化会拒绝。
    private func commit() {
        let expected = revision
        let page = TextPage("提交说明", text: "") { [weak self, relay, scope] text in
            guard let message = text.trimmed.nilIfEmpty else { throw ServiceError("请填写提交说明") }
            defer { self?.reload() }
            _ = try await relay.call(scope, .gitCommit, ["message": message, "revision": expected])
        }
        page.saveTitle = "提交"
        sheet(page, medium: true)
        page.loadViewIfNeeded()
        page.editor.becomeFirstResponder()
    }

    private func pickBranch() {
        sheet(BranchPage(relay, scope) { [weak self] name, create in
            self?.write(.gitCheckout, create ? ["branch": name, "create": true] : ["branch": name])
        }, medium: true)
    }
}

private final class BranchPage: ListPage, UISearchResultsUpdating {
    private var branches: [String] = []
    private var current = ""
    private var term = ""
    private let search = UISearchController(searchResultsController: nil)
    private let choose: (String, Bool) -> Void

    init(_ relay: HarnessRelay, _ scope: RelayScope, choose: @escaping (String, Bool) -> Void) {
        self.choose = choose
        super.init("切换分支", empty: "还没有分支")
        source = { [weak self] in
            let data = try await relay.call(scope, .gitBranches)
            guard let self else { return [] }
            current = data.flag("detached") ? "" : data.text("current")
            branches = data["branches"] as? [String] ?? data.rows("branches").map { $0.text("name") }
            return build()
        }
        navigationItem.rightBarButtonItem = buttonItem("plus", "新建分支") { [weak self] in
            self?.ask("新建分支", placeholder: "分支名", button: "新建") { self?.pick($0, create: true) }
        }
        search.searchResultsUpdater = self
        search.obscuresBackgroundDuringPresentation = false
        search.searchBar.placeholder = "搜索分支"
        navigationItem.searchController = search
        navigationItem.preferredSearchBarPlacement = .stacked
        navigationItem.hidesSearchBarWhenScrolling = false
    }
    required init?(coder: NSCoder) { nil }

    func updateSearchResults(for searchController: UISearchController) {
        let next = searchController.searchBar.text?.trimmed ?? ""
        guard next != term else { return }
        term = next
        sections = build()
    }

    private func build() -> [Section] {
        let names = term.isEmpty ? branches : branches.filter { $0.localizedCaseInsensitiveContains(term) }
        return [Section("", names.map { name in
            Item(name, "", symbol: "arrow.triangle.branch", id: name,
                 accessory: name == current ? UITableViewCell.AccessoryType.checkmark : .none) { [weak self] in
                guard let self else { return }
                if name == current { leave() } else { pick(name, create: false) }
            }
        })]
    }

    private func leave(_ done: (() -> Void)? = nil) {
        search.isActive = false
        navigationController?.dismiss(animated: true, completion: done)
    }
    private func pick(_ name: String, create: Bool) { leave { [choose] in choose(name, create) } }
}
