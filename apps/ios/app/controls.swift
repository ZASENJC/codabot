import UIKit

/// 独立的系统菜单来源。实际按钮负责命中和高亮，弹出菜单只占用按钮上方的空间。
class UpperMenuAnchor: UIButton {
    var onClose: (() -> Void)?

    init() {
        super.init(frame: .zero)
        configuration = .plain()
        configuration?.contentInsets = .zero
        isAccessibilityElement = false
        preferredMenuElementOrder = .fixed
        showsMenuAsPrimaryAction = true
    }
    required init?(coder: NSCoder) { nil }

    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool { false }

    override func menuAttachmentPoint(for configuration: UIContextMenuConfiguration) -> CGPoint {
        CGPoint(x: bounds.midX, y: bounds.minY - bounds.height)
    }

    override func contextMenuInteraction(_ interaction: UIContextMenuInteraction,
                                         willEndFor configuration: UIContextMenuConfiguration,
                                         animator: UIContextMenuInteractionAnimating?) {
        super.contextMenuInteraction(interaction, willEndFor: configuration, animator: animator)
        onClose?()
    }
}

/// 横向移动由控件自己处理的区域，例如远程终端。
protocol HorizontalInput: AnyObject {}

@MainActor
func allowsPageSwipe(_ target: UIView?, inside content: UIView) -> Bool {
    guard let target, target.isDescendant(of: content) else { return false }
    var ancestor: UIView? = target
    while let view = ancestor {
        if view is AttachmentStrip || view is HorizontalInput || view is UISlider { return false }
        if view.isFirstResponder && (view is UITextField || (view as? UITextView)?.isEditable == true) { return false }
        if let scroll = view as? UIScrollView, scroll.isScrollEnabled,
           scroll.contentSize.width > scroll.bounds.width + 1 { return false }
        if view === content { break }
        ancestor = view.superview
    }
    return true
}

/// 系统边缘和内容区交互返回优先。只有二者都没有接手的快速右划才退一层。
final class PageNavigation: UINavigationController, UIGestureRecognizerDelegate {
    private weak var origin: UIViewController?

    override func viewDidLoad() {
        super.viewDidLoad()
        let back = UISwipeGestureRecognizer(target: self, action: #selector(swipeBack))
        back.direction = .right
        back.delegate = self
        view.addGestureRecognizer(back)
        if let edge = interactivePopGestureRecognizer { back.require(toFail: edge) }
        if let content = interactiveContentPopGestureRecognizer { back.require(toFail: content) }
    }

    private var backPage: UIViewController? {
        guard viewControllers.count > 1, transitionCoordinator == nil, presentedViewController == nil,
              let page = topViewController, page === visibleViewController,
              !page.navigationItem.hidesBackButton, !page.isModalInPresentation else { return nil }
        return page
    }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        guard let page = backPage, allowsPageSwipe(touch.view, inside: page.view) else { return false }
        origin = page
        return true
    }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer,
                           shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
        guard let scroll = other.view as? UIScrollView else { return false }
        return other === scroll.panGestureRecognizer
    }

    @objc private func swipeBack() {
        guard let origin, origin === backPage else { return }
        if popViewController(animated: true) != nil { TouchFeedback.play(.selection) }
    }
}

extension UIViewController {
    func showError(_ error: Error, feedback: Bool = true) {
        guard !(error is CancellationError) else { return }
        let text = error.localizedDescription
        let alert = UIAlertController(title: "操作未完成", message: text, preferredStyle: .alert)
        alert.addAction(dialogAction(title: "好", style: .default))
        if viewIfLoaded?.window != nil && presentedViewController == nil {
            if feedback { TouchFeedback.play(.error, from: self) }
            present(alert, animated: true)
        } else if let child = presentedViewController as? UINavigationController {
            child.topViewController?.showError(error, feedback: feedback)
        }
    }

    @discardableResult
    func performTask(feedbackOnError: Bool = true, _ action: @escaping @MainActor () async throws -> Void) -> Task<Void, Never> {
        Task { @MainActor [weak self] in
            do { try await action() }
            catch { self?.showError(error, feedback: feedbackOnError) }
        }
    }

    func confirm(_ title: String, _ message: String, button: String, destructive: Bool = false,
                 action: @escaping () -> Void) {
        let alert = UIAlertController(title: title, message: message, preferredStyle: .alert)
        alert.addAction(dialogAction(title: "取消", style: .cancel))
        alert.addAction(dialogAction(title: button, style: destructive ? .destructive : .default) { _ in action() })
        present(alert, animated: true)
    }

    func ask(_ title: String, value: String = "", placeholder: String? = nil,
             button: String = "确定", action: @escaping (String) -> Void) {
        let alert = UIAlertController(title: title, message: nil, preferredStyle: .alert)
        alert.addTextField { field in field.text = value; field.placeholder = placeholder }
        alert.addAction(dialogAction(title: "取消", style: .cancel))
        alert.addAction(dialogAction(title: button, style: .default) { [weak alert] _ in
            if let text = alert?.textFields?.first?.text?.trimmed.nilIfEmpty { action(text) }
        })
        present(alert, animated: true)
    }

    func sheet(_ page: UIViewController, medium: Bool = false) {
        let navigation = PageNavigation(rootViewController: page)
        navigation.modalPresentationStyle = .pageSheet
        if let s = navigation.sheetPresentationController {
            s.detents = medium ? [.medium(), .large()] : [.large()]
            s.prefersGrabberVisible = true
        }
        if page.navigationItem.leftBarButtonItem == nil {
            page.navigationItem.leftBarButtonItem = UIBarButtonItem(systemItem: .close,
                primaryAction: touchAction { [weak navigation] _ in navigation?.dismiss(animated: true) })
        }
        present(navigation, animated: true)
    }

    func push(_ page: UIViewController) {
        if let split = splitViewController, !split.isCollapsed,
           let current = split.viewController(for: .primary) as? UINavigationController,
           current === navigationController {
            split.setViewController(PageNavigation(rootViewController: page), for: .secondary)
            split.show(.secondary)
        } else {
            navigationController?.pushViewController(page, animated: true)
        }
    }

    func choose(_ title: String, rows: [Item], multiple: Bool = false, selected: [String] = [],
                action: @escaping ([String]) -> Void) {
        let page = ChoicePage(title, rows: rows, selected: selected, multiple: multiple, action: action)
        sheet(page, medium: rows.count < 5)
    }
}

func roleImage(_ name: String) -> UIImage? {
    guard !name.isEmpty, !name.contains("/"), !name.contains("\\") else { return nil }
    return name == "codaAvatar" ? ClientProduct.bot.logo : UIImage(named: name)
}

func icon(_ symbol: String) -> UIImage? { UIImage(systemName: symbol) }

@MainActor
func buttonItem(_ symbol: String, _ title: String, action: @escaping () -> Void) -> UIBarButtonItem {
    let item = UIBarButtonItem(image: icon(symbol), primaryAction: touchAction(title: title) { _ in action() })
    item.accessibilityLabel = title
    return item
}

struct Item {
    let id: String
    let title: String
    let detail: String
    let symbol: String?
    let accessory: UITableViewCell.AccessoryType
    let action: (() -> Void)?
    init(_ title: String, _ detail: String = "", symbol: String? = nil, id: String = "",
         accessory: UITableViewCell.AccessoryType? = nil, action: (() -> Void)? = nil) {
        self.id = id
        self.title = title
        self.detail = detail
        self.symbol = symbol
        self.accessory = accessory ?? (action == nil ? .none : .disclosureIndicator)
        self.action = action
    }
}

struct Section {
    let title: String
    let items: [Item]
    let footer: String?
    init(_ title: String, _ items: [Item], footer: String? = nil) {
        self.title = title
        self.items = items
        self.footer = footer
    }
}

class ListPage: UITableViewController {
    var sections: [Section] = [] { didSet { if isViewLoaded { tableView.reloadData() } } }
    var request: Task<Void, Never>?
    var source: (() async throws -> [Section])?
    var emptyMessage: String?
    var portraits: BotPortraits?
    private var operation = UUID()

    init(_ title: String, empty: String? = nil, style: UITableView.Style = .insetGrouped, source: (() async throws -> [Section])? = nil) {
        self.source = source
        self.emptyMessage = empty
        super.init(style: style)
        self.title = title
    }

    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        tableView.rowHeight = UITableView.automaticDimension
        tableView.estimatedRowHeight = 62
        if source != nil {
            let refresh = UIRefreshControl()
            refresh.addAction(UIAction { [weak self] _ in self?.reload() }, for: .valueChanged)
            refreshControl = refresh
            reload()
        }
    }

    deinit { request?.cancel() }

    func reload() {
        guard let source else { return }
        request?.cancel()
        let token = UUID()
        operation = token
        if sections.isEmpty {
            let spinner = UIActivityIndicatorView(style: .medium)
            spinner.startAnimating()
            tableView.backgroundView = spinner
        }
        request = Task { [weak self] in
            defer { if self?.operation == token { self?.refreshControl?.endRefreshing() } }
            do {
                let groups = try await source()
                guard let self, self.operation == token, !Task.isCancelled else { return }
                sections = groups.filter { !$0.items.isEmpty || $0.footer != nil }
                tableView.backgroundView = nil
                if sections.isEmpty, let emptyMessage {
                    var state = UIContentUnavailableConfiguration.empty()
                    state.text = emptyMessage
                    tableView.backgroundView = state.makeContentView()
                }
            } catch is CancellationError {
                if self?.operation == token { self?.tableView.backgroundView = nil }
            } catch {
                guard let self, self.operation == token else { return }
                if sections.isEmpty {
                    var state = UIContentUnavailableConfiguration.empty()
                    state.text = error.localizedDescription
                    state.button.title = "重新加载"
                    state.buttonProperties.primaryAction = touchAction { [weak self] _ in self?.reload() }
                    tableView.backgroundView = state.makeContentView()
                } else { showError(error, feedback: refreshControl?.isRefreshing == true) }
            }
        }
    }

    override func numberOfSections(in tableView: UITableView) -> Int { sections.count }
    override func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int {
        sections[section].items.count
    }
    override func tableView(_ tableView: UITableView, titleForHeaderInSection section: Int) -> String? {
        sections[section].title.nilIfEmpty
    }
    override func tableView(_ tableView: UITableView, titleForFooterInSection section: Int) -> String? {
        sections[section].footer
    }
    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let row = sections[indexPath.section].items[indexPath.row]
        let cell = tableView.dequeueReusableCell(withIdentifier: "item") ?? UITableViewCell(style: .subtitle, reuseIdentifier: "item")
        var config = cell.defaultContentConfiguration()
        config.text = row.title
        config.textProperties.numberOfLines = 3
        config.secondaryText = row.detail.nilIfEmpty
        config.secondaryTextProperties.numberOfLines = 4
        config.secondaryTextProperties.color = .secondaryLabel
        let requestId = operation
        let asset = row.symbol.flatMap { name in
            portraits?.image(name) { [weak self, weak cell] image in
                guard let self, let cell, operation == requestId, self.tableView.indexPath(for: cell) == indexPath,
                      sections.indices.contains(indexPath.section), sections[indexPath.section].items.indices.contains(indexPath.row),
                      sections[indexPath.section].items[indexPath.row].symbol == name,
                      var content = cell.contentConfiguration as? UIListContentConfiguration else { return }
                content.image = image
                cell.contentConfiguration = content
            } ?? roleImage(name)
        }
        if let asset {
            config.image = asset
            config.imageProperties.maximumSize = CGSize(width: 38, height: 38)
            config.imageProperties.cornerRadius = 19
        } else {
            config.image = row.symbol.flatMap(icon)
            config.imageProperties.tintColor = .label
        }
        cell.contentConfiguration = config
        cell.accessoryType = row.accessory
        cell.selectionStyle = row.action == nil ? .none : .default
        return cell
    }
    override func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        tableView.deselectRow(at: indexPath, animated: true)
        guard let action = sections[indexPath.section].items[indexPath.row].action else { return }
        TouchFeedback.play(.selection)
        action()
    }
}

final class ChoicePage: ListPage {
    private let choices: [Item]
    private var selected: [String]
    private let multiple: Bool
    private let action: ([String]) -> Void

    init(_ title: String, rows: [Item], selected: [String], multiple: Bool, action: @escaping ([String]) -> Void) {
        self.choices = rows
        self.selected = selected
        self.multiple = multiple
        self.action = action
        super.init(title)
        if multiple {
            navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .done, primaryAction: touchAction { [weak self] _ in
                self?.finish()
            })
        }
        rebuild()
    }
    required init?(coder: NSCoder) { nil }
    private func finish() {
        let result = selected
        dismiss(animated: true) { [action] in action(result) }
    }
    private func rebuild() {
        sections = [Section("", choices.map { row in
            Item(row.title, row.detail, symbol: row.symbol, accessory: selected.contains(row.id) ? .checkmark : UITableViewCell.AccessoryType.none) { [weak self] in
                guard let self else { return }
                if !multiple { selected = [row.id]; finish(); return }
                if selected.contains(row.id) { selected.removeAll { $0 == row.id } }
                else { selected.append(row.id) }
                rebuild()
            }
        })]
    }
}

class TextPage: UIViewController {
    let editor = UITextView()
    var save: ((String) async throws -> Void)?
    var close: (() -> Void)?
    var latest: (() async throws -> String)?
    private let content: String
    private let code: Bool

    init(_ title: String, text: String, code: Bool = false, save: ((String) async throws -> Void)? = nil) {
        content = text
        self.code = code
        self.save = save
        super.init(nibName: nil, bundle: nil)
        self.title = title
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        editor.isEditable = save != nil
        editor.backgroundColor = .clear
        editor.font = code ? .monospacedSystemFont(ofSize: 14, weight: .regular) : .preferredFont(forTextStyle: .body)
        editor.adjustsFontForContentSizeCategory = true
        editor.textContainerInset = UIEdgeInsets(top: 18, left: 16, bottom: 24, right: 16)
        if save == nil && !code {
            editor.attributedText = content.renderedMarkdown(font: .preferredFont(forTextStyle: .body))
        } else { editor.text = content }
        editor.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(editor)
        NSLayoutConstraint.activate([
            editor.leadingAnchor.constraint(equalTo: view.leadingAnchor), editor.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            editor.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor), editor.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor)
        ])
        if let save {
            isModalInPresentation = true
            navigationItem.leftBarButtonItem = UIBarButtonItem(systemItem: .cancel, primaryAction: touchAction { [weak self] _ in
                guard let self else { return }
                if editor.text == content { dismiss(animated: true) }
                else { confirm("放弃更改？", "未保存的内容将丢失。", button: "放弃", destructive: true) { self.dismiss(animated: true) } }
            })
            navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .save, primaryAction: touchAction { [weak self] _ in
                guard let self else { return }
                navigationItem.rightBarButtonItem?.isEnabled = false
                editor.isEditable = false
                performTask {
                    defer {
                        self.navigationItem.rightBarButtonItem?.isEnabled = true
                        self.editor.isEditable = true
                    }
                    do {
                        try await save(self.editor.text)
                        TouchFeedback.play(.success, from: self)
                        self.dismiss(animated: true)
                    } catch let error as ServiceError where error.status == 409 && self.latest != nil {
                        guard let fetch = self.latest else { throw error }
                        let remote = try await fetch()
                        TouchFeedback.play(.warning, from: self)
                        self.navigationItem.prompt = "版本有变化，当前草稿已保留"
                        let options = UIAlertController(title: "文档已更新", message: "你的修改尚未保存。可先复制草稿，重新打开最新版本再编辑。", preferredStyle: .alert)
                        options.addAction(dialogAction(title: "查看最新版本", style: .default) { _ in
                            self.sheet(TextPage("最新版本", text: remote))
                        })
                        options.addAction(dialogAction(title: "复制草稿", style: .default) { _ in
                            UIPasteboard.general.string = self.editor.text
                        })
                        options.addAction(dialogAction(title: "保留草稿", style: .cancel))
                        self.present(options, animated: true)
                    }
                }
            })
        }
    }
    deinit { close?() }
}
