import UIKit

enum SessionDestination: Equatable {
    /// 本机会话，参数是手机上的会话文件。
    case conversation(String)
    /// 远端会话，参数是主工作机上的会话文件。
    case remote(String)
    case create
    case settings
}

/// 浮层和宽屏左栏共用一套卡片。头像、加载取消与重试沿用通用列表。
final class SessionCards: ListPage {
    private var times: [String: String] = [:]
    private var remoteRows = Set<String>()
    private var offlineRows = Set<String>()
    /// 远端会话的头像从主工作机读取。
    var remotePortraits: BotPortraits?
    var choose: ((SessionDestination) -> Void)?
    private static let kernelNames = ["codex": "Codex", "codexCoda": "Codex · Coda 模型", "agy": "Antigravity"]

    init() { super.init("会话", style: .plain) }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        tableView.backgroundColor = .clear
        tableView.separatorStyle = .none
        tableView.contentInsetAdjustmentBehavior = .never
        tableView.sectionHeaderTopPadding = 0
        tableView.estimatedRowHeight = 96
        tableView.showsVerticalScrollIndicator = false
    }

    /// 本机与远端合并后的会话，行标识为「执行端:会话标识」。远端卡片写明电脑名和外部内核，
    /// 电脑离线时置灰并提示可改到本机继续。
    func entries(_ sessions: [Record], current: String, computer: String) -> [Section] {
        times.removeAll(keepingCapacity: true)
        remoteRows.removeAll(keepingCapacity: true)
        offlineRows.removeAll(keepingCapacity: true)
        let items = sessions.compactMap { bot -> Item? in
            guard let file = bot.text("file").nilIfEmpty, let key = bot.text("key").nilIfEmpty else { return nil }
            let remote = bot.text("side") == "remote"
            let id = (remote ? "remote:" : "local:") + key
            let members = bot["members"] as? [String]
            let avatar = members == nil ? bot.text("avatar", "codaAvatar") : "person.2.fill"
            let preview = bot.text("preview").trimmed.nilIfEmpty ?? members.map { "群聊 · \($0.count) 位成员" }
                ?? bot.object("intro").text("greeting")
            var detail = preview
            if remote {
                remoteRows.insert(id)
                let place: String
                if bot.flag("offline") {
                    offlineRows.insert(id)
                    place = "离线 · 可改到本机继续"
                } else {
                    place = [computer, Self.kernelNames[bot.text("kernel")]].compactMap { $0 }.joined(separator: " · ")
                }
                detail = preview.isEmpty ? place : place + "\n" + preview
            }
            times[id] = bot.flag("running") ? "回复中" : Self.time(bot.text("modified"))
            let destination: SessionDestination = remote ? .remote(file) : .conversation(file)
            return Item(bot.text("name", "Coda"), detail, symbol: avatar, id: id,
                        accessory: id == current ? .checkmark : UITableViewCell.AccessoryType.none) { [weak self] in
                self?.choose?(destination)
            }
        }
        return [Section("", items)]
    }

    private static func time(_ value: String) -> String? {
        guard let date = (try? Date(value, strategy: .iso8601.time(includingFractionalSeconds: true)))
                ?? (try? Date(value, strategy: .iso8601)), date.timeIntervalSince1970 > 0 else { return nil }
        if Calendar.current.isDateInToday(date) { return date.formatted(date: .omitted, time: .shortened) }
        if Calendar.current.isDateInYesterday(date) { return "昨天" }
        return date.formatted(.dateTime.month().day())
    }

    override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = super.tableView(tableView, cellForRowAt: indexPath)
        let row = sections[indexPath.section].items[indexPath.row]
        let selected = row.accessory == .checkmark
        let large = traitCollection.preferredContentSizeCategory.isAccessibilityCategory
        let narrow = tableView.bounds.width < 300
        let size: CGFloat = narrow ? 38 : 46
        var background = UIBackgroundConfiguration.clear()
        background.cornerRadius = 22
        background.backgroundInsets = .init(top: 5, leading: 0, bottom: 5, trailing: 0)
        background.backgroundColor = selected ? UIColor.systemBlue.withAlphaComponent(0.14) : .secondarySystemGroupedBackground
        cell.backgroundConfiguration = background
        cell.tintColor = .systemBlue
        cell.accessoryType = .none
        if var content = cell.contentConfiguration as? UIListContentConfiguration {
            content.directionalLayoutMargins = .init(top: 20, leading: narrow ? 12 : 16, bottom: 20, trailing: 10)
            content.imageToTextPadding = narrow ? 10 : 13
            content.textToSecondaryTextVerticalPadding = 5
            content.imageProperties.maximumSize = CGSize(width: size, height: size)
            content.imageProperties.reservedLayoutSize = CGSize(width: size, height: size)
            content.imageProperties.cornerRadius = size / 2
            content.textProperties.font = .preferredFont(forTextStyle: .headline)
            content.textProperties.numberOfLines = large ? 0 : 1
            content.secondaryTextProperties.font = .preferredFont(forTextStyle: .subheadline)
            content.secondaryTextProperties.numberOfLines = large ? 3 : 2
            if offlineRows.contains(row.id) { content.textProperties.color = .secondaryLabel }
            if remoteRows.contains(row.id), let name = row.symbol, name.hasPrefix("assets/"), let remote = remotePortraits {
                let id = row.id
                let image = remote.image(name) { [weak self, weak cell] image in
                    guard let self, let cell, let path = tableView.indexPath(for: cell),
                          sections.indices.contains(path.section), sections[path.section].items.indices.contains(path.row),
                          sections[path.section].items[path.row].id == id,
                          var current = cell.contentConfiguration as? UIListContentConfiguration else { return }
                    current.image = image
                    cell.contentConfiguration = current
                }
                content.image = image ?? ClientProduct.bot.logo
            }
            cell.contentConfiguration = content
        }
        let time = times[row.id]
        let info = UIStackView()
        info.axis = .vertical
        info.alignment = .trailing
        info.spacing = 8
        if let time, !large, !narrow {
            let label = UILabel()
            label.font = .preferredFont(forTextStyle: .caption1)
            label.adjustsFontForContentSizeCategory = true
            label.textColor = .secondaryLabel
            label.text = time
            info.addArrangedSubview(label)
        }
        if selected {
            let check = UIImageView(image: icon("checkmark.circle.fill"))
            check.tintColor = .systemBlue
            info.addArrangedSubview(check)
        }
        info.frame.size = info.systemLayoutSizeFitting(UIView.layoutFittingCompressedSize)
        cell.accessoryView = info.arrangedSubviews.isEmpty ? nil : info
        cell.accessibilityLabel = [row.title, row.detail.nilIfEmpty, time].compactMap { $0 }.joined(separator: "，")
        cell.accessibilityTraits = selected ? [.button, .selected] : .button
        return cell
    }
}

final class SessionPanel: UIViewController {
    let cards = SessionCards()
    private let column: Bool
    private let location: String
    private let scope: String?
    private let blur = UIVisualEffectView()
    private let content = UIView()
    private let shade = CAGradientLayer()
    var perform: ((SessionDestination) -> Void)?
    /// 「全部 · 本机 · 远端」筛选变化。未绑定主工作机时不显示筛选。
    var scopeChanged: ((String) -> Void)?
    static let scopes = [("all", "全部"), ("local", "本机"), ("remote", "远端")]

    init(column: Bool, location: String, scope: String?) {
        self.column = column
        self.location = location
        self.scope = scope
        super.init(nibName: nil, bundle: nil)
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.accessibilityViewIsModal = !column
        if !column {
            blur.frame = view.bounds
            blur.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            view.addSubview(blur)
            shade.startPoint = CGPoint(x: 0, y: 0.5)
            shade.endPoint = CGPoint(x: 1, y: 0.5)
            shade.locations = [0, 0.60, 1]
            blur.contentView.layer.addSublayer(shade)
            updateShade()
            registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (page: SessionPanel, _: UITraitCollection) in
                page.updateShade()
            }
        } else { view.backgroundColor = .systemGroupedBackground }
        let title = UILabel()
        title.text = "会话"
        title.font = UIFontMetrics(forTextStyle: column ? .title2 : .largeTitle).scaledFont(
            for: .systemFont(ofSize: column ? 22 : 30, weight: .bold), maximumPointSize: 42)
        title.adjustsFontForContentSizeCategory = true
        title.accessibilityTraits = .header
        title.setContentCompressionResistancePriority(.required, for: .horizontal)
        let subtitle = UILabel()
        subtitle.text = location
        subtitle.textColor = .secondaryLabel
        subtitle.font = UIFontMetrics(forTextStyle: .subheadline).scaledFont(for: .systemFont(ofSize: 15), maximumPointSize: 26)
        subtitle.adjustsFontForContentSizeCategory = true
        let header = UIStackView(arrangedSubviews: [title, subtitle])
        header.spacing = 12
        header.alignment = .center
        if !column {
            let close = UIButton(configuration: .glass(), primaryAction: touchAction { [weak self] _ in self?.close() })
            close.accessibilityLabel = "收起会话侧栏"
            close.configuration?.image = icon("xmark")
            close.configuration?.cornerStyle = .capsule
            close.widthAnchor.constraint(equalToConstant: 44).isActive = true
            close.heightAnchor.constraint(equalToConstant: 44).isActive = true
            header.addArrangedSubview(close)
        }
        let create = actionButton("新建", symbol: "square.and.pencil", destination: .create)
        create.tintColor = .systemBlue
        create.accessibilityHint = "新建角色或群聊"
        let settings = actionButton("设置", symbol: "gearshape", destination: .settings)
        let footer = UIStackView(arrangedSubviews: [create, UIView(), settings])
        footer.alignment = .center
        footer.spacing = 6
        footer.isLayoutMarginsRelativeArrangement = true
        footer.directionalLayoutMargins = .init(top: 0, leading: column ? 0 : 12, bottom: 0, trailing: column ? 0 : 12)
        content.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(content)
        addChild(cards)
        var rows: [UIView] = [header]
        if let scope {
            let filter = UISegmentedControl(items: Self.scopes.map(\.1))
            filter.selectedSegmentIndex = Self.scopes.firstIndex { $0.0 == scope } ?? 0
            filter.accessibilityLabel = "会话范围"
            filter.addAction(UIAction { [weak self, weak filter] _ in
                guard let self, let filter, Self.scopes.indices.contains(filter.selectedSegmentIndex) else { return }
                TouchFeedback.play(.selection)
                scopeChanged?(Self.scopes[filter.selectedSegmentIndex].0)
            }, for: .valueChanged)
            rows.append(filter)
        }
        let stack = UIStackView(arrangedSubviews: rows + [cards.view!, footer])
        stack.axis = .vertical
        stack.spacing = column ? 8 : 16
        stack.translatesAutoresizingMaskIntoConstraints = false
        content.addSubview(stack)
        cards.didMove(toParent: self)
        let safe = view.safeAreaLayoutGuide
        let margin: CGFloat = column ? 12 : 20
        let full = content.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -margin)
        full.priority = .defaultHigh
        NSLayoutConstraint.activate([
            content.leadingAnchor.constraint(equalTo: safe.leadingAnchor, constant: margin),
            content.widthAnchor.constraint(lessThanOrEqualToConstant: 560), full,
            content.topAnchor.constraint(equalTo: safe.topAnchor, constant: column ? 12 : 18),
            content.bottomAnchor.constraint(equalTo: safe.bottomAnchor, constant: -12),
            stack.topAnchor.constraint(equalTo: content.topAnchor), stack.bottomAnchor.constraint(equalTo: content.bottomAnchor),
            stack.leadingAnchor.constraint(equalTo: content.leadingAnchor), stack.trailingAnchor.constraint(equalTo: content.trailingAnchor),
            create.heightAnchor.constraint(greaterThanOrEqualToConstant: 50), settings.heightAnchor.constraint(greaterThanOrEqualToConstant: 50)
        ])
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        if !column { shade.frame = blur.contentView.bounds }
    }

    private func updateShade() {
        let dark = traitCollection.userInterfaceStyle == .dark
        let tone: UIColor = dark ? .black : .white
        let values: [CGFloat] = dark ? [0.10, 0.88, 0.94] : [0.1, 0.62, 0.8]
        shade.colors = values.map { tone.withAlphaComponent($0).cgColor }
    }

    private func actionButton(_ title: String, symbol: String, destination: SessionDestination) -> UIButton {
        var style: UIButton.Configuration = destination == .create ? .prominentGlass() : .glass()
        style.baseForegroundColor = destination == .create ? .white : .label
        style.preferredSymbolConfigurationForImage = .init(pointSize: 19, weight: .medium)
        style.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { value in
            var result = value
            result.font = UIFontMetrics(forTextStyle: .headline).scaledFont(
                for: .systemFont(ofSize: 17, weight: .semibold), maximumPointSize: 22)
            return result
        }
        style.cornerStyle = .capsule
        style.image = icon(symbol)
        style.imagePadding = 7
        style.title = title
        style.contentInsets = .init(top: 10, leading: column ? 10 : 23, bottom: 10, trailing: column ? 10 : 23)
        return UIButton(configuration: style, primaryAction: touchAction { [weak self] _ in self?.perform?(destination) })
    }

    func reveal(_ visible: Bool, offset: CGFloat = 0) {
        blur.effect = visible ? UIBlurEffect(style: .systemMaterial) : nil
        blur.contentView.alpha = visible ? 1 : 0
        content.alpha = visible ? 1 : 0
        content.transform = visible || UIAccessibility.isReduceMotionEnabled ? .identity :
            CGAffineTransform(translationX: offset, y: 0)
    }

    @objc func close() {
        guard !column, !isBeingDismissed else { return }
        dismiss(animated: true)
    }

    override func accessibilityPerformEscape() -> Bool {
        guard !column else { return false }
        close()
        return true
    }
}
