import UIKit

extension ClientProduct {
    var logo: UIImage? {
        UIImage(named: "module" + rawValue.prefix(1).uppercased() + rawValue.dropFirst())
    }
}

private final class ModuleButton: UIButton {
    let product: ClientProduct

    init(_ product: ClientProduct) {
        self.product = product
        super.init(frame: .zero)
        accessibilityLabel = product.title
    }
    required init?(coder: NSCoder) { nil }
}

/// 只在系统把整行材质和标签内容分开合成时去除底托，保持系统点击区域和手势。
private final class ModuleTabBar: UITabBar {
    private lazy var updates: UIUpdateLink = {
        let link = UIUpdateLink(view: self)
        // 按压时系统会另加整行高光。仅观察已有的显示更新，不请求连续刷新。
        link.addAction(to: .beforeCATransactionCommit) { [weak self] _, _ in
            self?.updateMaterial(resize: false)
        }
        return link
    }()

    override func didMoveToWindow() {
        super.didMoveToWindow()
        updates.isEnabled = window != nil
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        updateMaterial(resize: true)
    }

    // ACT: iOS 26 的材质与内容共用一组图层。系统层次变化时保留原生外观，不隐藏未知图层。
    private func updateMaterial(resize: Bool) {
        for container in layer.sublayers ?? [] {
            guard let group = container.delegate as? UIView,
                  let planes = container.sublayers, (2...3).contains(planes.count),
                  let content = planes.first(where: { $0 === group.layer }),
                  !content.bounds.isEmpty else { continue }
            for plane in planes where plane !== content && !plane.isHidden {
                guard plane.bounds.size == content.bounds.size,
                      let decoration = plane.delegate as? UIView, decoration !== group,
                      !(decoration is UIControl), !group.subviews.contains(decoration) else { continue }
                plane.isHidden = true
            }
            guard resize else { continue }
            // 只收窄选中材质，图标和标签响应范围不变。
            let candidates = group.subviews.filter { child in
                child.bounds.width > 0 && child.bounds.width < group.bounds.width &&
                child.subviews.count == 1 && !(child is UIControl) && !(child.subviews.first is UIControl)
            }
            if candidates.count == 1, let capsule = candidates.first {
                let scale = min(1, max(0.76, 50 / capsule.bounds.width))
                let adjustment = CATransform3DMakeScale(scale, 1, 1)
                if !CATransform3DEqualToTransform(capsule.layer.sublayerTransform, adjustment) {
                    capsule.layer.sublayerTransform = adjustment
                }
            }
        }
    }
}

/// 选中胶囊、按压和跟手滑动全部由 UIKit 的标签栏渲染。
final class ModuleDock: UIView, UITabBarDelegate, UIDragInteractionDelegate, UIDropInteractionDelegate {
    static let height: CGFloat = 62
    private let storageKey = "coda.ios.pinnedModules"
    private var pinned: [ClientProduct] = []
    private let bar = ModuleTabBar()
    private let launcher = UpperMenuAnchor()
    private let more = UITabBarItem(title: nil, image: icon("circle.grid.2x2"), selectedImage: nil)
    private var items: [ClientProduct: UITabBarItem] = [:]
    private var images: [ClientProduct: UIImage] = [:]
    private var dragOrder: [ClientProduct]?
    private weak var editor: DockEditor?
    weak var presenter: UIViewController?
    var select: ((ClientProduct) -> Void)?
    var selected: ClientProduct = .bot {
        didSet {
            if selected != oldValue { configureMenu() }
            syncSelection()
        }
    }

    override init(frame: CGRect) {
        super.init(frame: frame)
        for raw in UserDefaults.standard.stringArray(forKey: storageKey) ?? [] {
            if let id = ClientProduct(rawValue: raw), !pinned.contains(id) { pinned.append(id) }
        }
        if !pinned.contains(.bot) { pinned.insert(.bot, at: 0) }
        launcher.onClose = { [weak self] in self?.syncSelection() }
        addSubview(launcher)
        bar.delegate = self
        // 只让系统对增删项目做一次布局动画，不在动画中同时改变标签栏宽度。
        bar.itemPositioning = .centered
        bar.itemWidth = 80
        bar.itemSpacing = 8
        bar.tintColor = .label
        bar.unselectedItemTintColor = .secondaryLabel
        let appearance = UITabBarAppearance()
        appearance.configureWithTransparentBackground()
        bar.standardAppearance = appearance
        bar.scrollEdgeAppearance = appearance
        addSubview(bar)
        more.accessibilityLabel = "模块"
        enableDragging(bar)
        bar.addInteraction(UIDropInteraction(delegate: self))
        prepareImages()
        registerForTraitChanges([UITraitUserInterfaceStyle.self, UITraitDisplayScale.self]) { (dock: ModuleDock, _: UITraitCollection) in
            dock.prepareImages()
        }
        NotificationCenter.default.addObserver(self, selector: #selector(reset), name: UIApplication.didEnterBackgroundNotification, object: nil)
    }
    required init?(coder: NSCoder) { nil }

    private func prepareImages() {
        for id in ClientProduct.allCases {
            let size: CGFloat = id == .bot ? 29 : 25
            guard let original = id.logo else { continue }
            let thumb = original.preparingThumbnail(of: CGSize(width: size, height: size)) ?? original
            let image = thumb.cgImage.map { UIImage(cgImage: $0, scale: CGFloat($0.width) / size, orientation: .up) } ?? thumb
            let full = image.withRenderingMode(.alwaysOriginal)
            images[id] = full
            let faded = UIGraphicsImageRenderer(size: full.size).image { _ in
                full.draw(at: .zero, blendMode: .normal, alpha: 0.56)
            }.withRenderingMode(.alwaysOriginal)
            let item = UITabBarItem(title: nil, image: faded, selectedImage: full)
            item.accessibilityLabel = id.title
            items[id] = item
        }
        refreshItems(animated: false)
    }

    private func refreshItems(animated: Bool) {
        configureMenu()
        configureAccessibility()
        bar.setItems(pinned.compactMap { items[$0] } + [more], animated: animated && !UIAccessibility.isReduceMotionEnabled)
        syncSelection()
        setNeedsLayout()
    }

    private func syncSelection() {
        let item = pinned.contains(selected) ? items[selected] : more
        if bar.selectedItem !== item { bar.selectedItem = item }
    }

    func tabBar(_ tabBar: UITabBar, didSelect item: UITabBarItem) {
        if item === more {
            if let editor {
                editor.dismiss(animated: true)
                syncSelection()
            } else {
                launcher.performPrimaryAction()
            }
        } else if let id = pinned.first(where: { items[$0] === item }) {
            activate(id)
            syncSelection()
        }
    }

    private func activate(_ id: ClientProduct) {
        editor?.dismiss(animated: true)
        select?(id)
    }

    private func configureMenu() {
        let modules = ClientProduct.allCases.filter { !pinned.contains($0) }
        var rows: [UIMenuElement] = []
        // 使用原生菜单的横排分组，菜单位置、材质、转场和点外部关闭都由系统处理。
        let columns = modules.count == 4 ? 2 : 3
        for i in stride(from: 0, to: modules.count, by: columns) {
            let actions = modules[i..<min(i + columns, modules.count)].map { id in
                UIAction(title: id.title, image: images[id], state: id == selected ? .on : .off) { [weak self] _ in
                    self?.activate(id)
                }
            }
            let group = UIMenu(options: .displayInline, children: actions)
            group.preferredElementSize = .medium
            rows.append(group)
        }
        rows.append(UIAction(title: "编辑底栏", image: icon("slider.horizontal.3")) { [weak self] _ in self?.edit() })
        launcher.menu = UIMenu(children: rows)
    }

    private func edit() {
        guard let presenter, presenter.presentedViewController == nil else { return }
        let panel = DockEditor()
        panel.modalPresentationStyle = .popover
        guard let popover = panel.popoverPresentationController else { return }
        // 编辑过程中收纳项会移动，弹出框固定锚定整组，避免跟随单个图标跳动。
        popover.sourceView = bar
        popover.sourceRect = bar.bounds
        popover.permittedArrowDirections = .down
        popover.delegate = panel
        popover.passthroughViews = [bar]
        editor = panel
        panel.dock = self
        panel.refresh()
        presenter.present(panel, animated: true)
    }

    fileprivate var order: [ClientProduct] { pinned }
    fileprivate func toggle(_ id: ClientProduct) {
        guard id != .bot else { return }
        commit(pinned.contains(id) ? pinned.filter { $0 != id } : pinned + [id])
    }

    private func configureAccessibility() {
        for (index, id) in pinned.enumerated() {
            let item = items[id]
            item?.accessibilityHint = "长按拖动以调整位置"
            var actions: [UIAccessibilityCustomAction] = []
            for offset in [-1, 1] where pinned.indices.contains(index + offset) {
                actions.append(UIAccessibilityCustomAction(name: offset < 0 ? "向左移" : "向右移") { [weak self] _ in
                    guard let self, let i = pinned.firstIndex(of: id), pinned.indices.contains(i + offset) else { return false }
                    var next = pinned
                    next.swapAt(i, i + offset)
                    commit(next)
                    return true
                })
            }
            if id != .bot {
                actions.append(UIAccessibilityCustomAction(name: "移回模块栏") { [weak self] _ in
                    self?.toggle(id)
                    return true
                })
            }
            item?.accessibilityCustomActions = actions
        }
    }

    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        bar.frame.contains(point)
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let safe = bounds.inset(by: safeAreaInsets)
        let width = min(max(0, safe.width - 16), 560)
        let originY = safe.maxY - Self.height + min(14, safeAreaInsets.bottom)
        bar.frame = CGRect(x: safe.midX - width / 2, y: originY, width: width, height: Self.height)
        bar.layoutIfNeeded()
        let item = more.frame(in: self).flatMap { $0.isEmpty ? nil : $0 }
        // 菜单展开前，系统读取上一次布局的来源位置。
        let size = CGSize(width: 44, height: 32)
        let center = item?.midX ?? bar.frame.midX
        launcher.frame = CGRect(origin: CGPoint(x: center - size.width / 2, y: bar.frame.minY - 14 - size.height), size: size)
    }

    private func commit(_ next: [ClientProduct]) {
        guard next.contains(.bot), Set(next).count == next.count else { return }
        pinned = next
        UserDefaults.standard.set(next.map(\.rawValue), forKey: storageKey)
        refreshItems(animated: true)
        editor?.refresh()
    }

    fileprivate func enableDragging(_ view: UIView) {
        let interaction = UIDragInteraction(delegate: self)
        interaction.isEnabled = true
        view.addInteraction(interaction)
    }

    private func slot(at point: CGPoint) -> Int {
        let tabs = bar.items ?? []
        let step = min(bar.itemWidth + bar.itemSpacing, bar.bounds.width / CGFloat(max(1, tabs.count)))
        func center(_ index: Int) -> CGFloat {
            if let rect = tabs[index].frame(in: bar), !rect.isEmpty { return rect.midX }
            let offset = CGFloat(index) - CGFloat(tabs.count - 1) / 2
            return bar.bounds.midX + offset * step
        }
        return tabs.indices.min { abs(center($0) - point.x) < abs(center($1) - point.x) } ?? pinned.count
    }

    func dragInteraction(_ interaction: UIDragInteraction, sessionIsRestrictedToDraggingApplication session: UIDragSession) -> Bool { true }
    func dragInteraction(_ interaction: UIDragInteraction, itemsForBeginning session: UIDragSession) -> [UIDragItem] {
        let id: ClientProduct?
        if interaction.view === bar {
            let index = slot(at: session.location(in: bar))
            guard pinned.indices.contains(index) else { return [] }
            id = pinned[index]
        } else { id = (interaction.view as? ModuleButton)?.product }
        guard let id, id != .bot || pinned.count > 1 else { return [] }
        let item = UIDragItem(itemProvider: NSItemProvider(object: id.title as NSString))
        item.localObject = id
        item.previewProvider = { [weak self] in
            guard let image = self?.images[id] else { return nil }
            return UIDragPreview(view: UIImageView(image: image))
        }
        session.localContext = self
        return [item]
    }

    func dragInteraction(_ interaction: UIDragInteraction, session: UIDragSession, didEndWith operation: UIDropOperation) { reset() }
    @objc private func reset() { dragOrder = nil; syncSelection() }

    func dropInteraction(_ interaction: UIDropInteraction, canHandle session: UIDropSession) -> Bool {
        session.localDragSession?.localContext as? ModuleDock === self && session.items.count == 1
    }

    private func proposedOrder(_ interaction: UIDropInteraction, _ session: UIDropSession) -> [ClientProduct]? {
        guard let id = session.items.first?.localObject as? ClientProduct else { return nil }
        var order = pinned.filter { $0 != id }
        let index = slot(at: session.location(in: bar))
        if interaction.view !== bar || (pinned.contains(id) && index == pinned.count) {
            return id == .bot || !pinned.contains(id) ? nil : order
        }
        order.insert(id, at: min(index, order.count))
        return order
    }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidUpdate session: UIDropSession) -> UIDropProposal {
        let next = proposedOrder(interaction, session)
        if next != dragOrder {
            dragOrder = next
            UISelectionFeedbackGenerator().selectionChanged()
        }
        return UIDropProposal(operation: next == nil ? .cancel : .move)
    }
    func dropInteraction(_ interaction: UIDropInteraction, sessionDidExit session: UIDropSession) { dragOrder = nil }
    func dropInteraction(_ interaction: UIDropInteraction, performDrop session: UIDropSession) {
        if let next = proposedOrder(interaction, session) { commit(next) }
        reset()
    }
}

/// UIMenu 的原生菜单项不能作为拖放源。仅在选择“编辑底栏”后用系统弹出框提供可拖动的控件。
private final class DockEditor: UIViewController, UIPopoverPresentationControllerDelegate {
    weak var dock: ModuleDock?
    private var buttons: [ClientProduct: ModuleButton] = [:]
    private let rows = UIStackView()

    override func viewDidLoad() {
        super.viewDidLoad()
        guard let dock else { return }
        view.addInteraction(UIDropInteraction(delegate: dock))
        let title = UILabel()
        title.text = "编辑底栏"
        title.font = .preferredFont(forTextStyle: .headline)
        title.accessibilityTraits = .header
        let done = UIButton(configuration: .plain(), primaryAction: UIAction(title: "完成") { [weak self] _ in
            self?.dismiss(animated: true)
        })
        let header = UIStackView(arrangedSubviews: [title, UIView(), done])
        header.alignment = .center
        let hint = UILabel()
        hint.text = "轻点固定或收纳，也可长按拖到底栏。"
        hint.font = .preferredFont(forTextStyle: .footnote)
        hint.textColor = .secondaryLabel
        hint.numberOfLines = 0
        rows.axis = .vertical
        rows.spacing = 8
        let content = UIStackView(arrangedSubviews: [header, rows, hint])
        content.axis = .vertical
        content.spacing = 8
        content.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(content)
        let safe = view.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            content.topAnchor.constraint(equalTo: safe.topAnchor, constant: 10),
            content.leadingAnchor.constraint(equalTo: safe.leadingAnchor, constant: 16),
            content.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -16),
        ])
        var row: UIStackView!
        for (i, id) in ClientProduct.allCases.filter({ $0 != .bot }).enumerated() {
            if i.isMultiple(of: 2) {
                row = UIStackView()
                row.distribution = .fillEqually
                row.spacing = 8
                rows.addArrangedSubview(row)
            }
            let button = ModuleButton(id)
            var style = UIButton.Configuration.tinted()
            style.cornerStyle = .large
            style.image = dock.image(for: id)
            style.imagePadding = 6
            style.titleLineBreakMode = .byTruncatingTail
            style.contentInsets = .init(top: 9, leading: 4, bottom: 9, trailing: 4)
            style.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attributes in
                var text = attributes
                text.font = .preferredFont(forTextStyle: .subheadline)
                return text
            }
            button.configuration = style
            button.addAction(UIAction { [weak dock] _ in dock?.toggle(id) }, for: .primaryActionTriggered)
            dock.enableDragging(button)
            buttons[id] = button
            row.addArrangedSubview(button)
        }
        refresh()
        let size = content.systemLayoutSizeFitting(CGSize(width: 270, height: 0),
            withHorizontalFittingPriority: .required, verticalFittingPriority: .fittingSizeLevel)
        preferredContentSize = CGSize(width: 302, height: ceil(size.height) + 32)
    }
    func refresh() {
        guard let dock else { return }
        for (id, button) in buttons {
            let pinned = dock.order.contains(id)
            button.configuration?.title = id.title
            button.configuration?.subtitle = pinned ? "已固定" : "添加"
            button.accessibilityValue = pinned ? "已固定" : "未固定"
            button.accessibilityHint = pinned ? "轻点收纳" : "轻点固定，或长按拖到底栏"
            button.tintColor = pinned ? .systemBlue : .label
        }
    }
    func adaptivePresentationStyle(for controller: UIPresentationController, traitCollection: UITraitCollection) -> UIModalPresentationStyle { .none }
}

private extension ModuleDock {
    func image(for id: ClientProduct) -> UIImage? { images[id] }
}
