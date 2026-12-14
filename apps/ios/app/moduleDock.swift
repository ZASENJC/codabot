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

/// 按压改由底栏的玻璃镜片表现，屏蔽系统高亮，图标本身不会变暗。
private final class DockButton: UIButton {
    override var isHighlighted: Bool {
        get { false }
        set {}
    }
}

/// iOS 26 标签栏拖动时边缘带色散的透镜只由私有类 `_UILiquidLensView` 提供，没有公开接口。
/// 按维护者决定试用：方法名取自其公开的替代实现，运行时缺类或缺方法时退回公开玻璃，不调用未确认的接口。
@objc private protocol LiquidLens {
    init()
    var restingBackgroundColor: UIColor? { get set }
    func setWarpsContentBelow(_ warpsContentBelow: Bool)
    func setLifted(_ lifted: Bool, animated: Bool, alongsideAnimations: (() -> Void)?, completion: ((Bool) -> Void)?)
}

private func makeLiquidLens() -> (UIView & LiquidLens)? {
    guard let lensClass = NSClassFromString("_UILiquidLensView") as? UIView.Type else { return nil }
    let required = ["init", "setRestingBackgroundColor:", "setWarpsContentBelow:", "setLifted:animated:alongsideAnimations:completion:"]
    guard required.allSatisfy({ lensClass.instancesRespond(to: NSSelectorFromString($0)) }) else { return nil }
    class_addProtocol(lensClass, LiquidLens.self)
    return (lensClass as? LiquidLens.Type)?.init() as? UIView & LiquidLens
}

/// 按钮只表示实际打开的页面。按下或横滑时显示系统透镜，静止时不显示，不修改标签栏的内部图层。
final class ModuleDock: UIView, UIGestureRecognizerDelegate, UIDragInteractionDelegate, UIDropInteractionDelegate {
    static let height: CGFloat = 62
    private let storageKey = "coda.ios.pinnedModules"
    private var pinned: [ClientProduct] = []
    private let bar = UIView()
    private let launcher = UpperMenuAnchor()
    private let more = DockButton()
    private let grid = icon("circle.grid.2x2")
    private var items: [ClientProduct: UIButton] = [:]
    private var buttons: [UIButton] = []
    private var images: [ClientProduct: UIImage] = [:]
    private let lens = UIVisualEffectView()
    private let liquid = makeLiquidLens()
    private var lensShown = false
    private let slide = UIPanGestureRecognizer()
    private var hovered: Int?
    private var pressed: UIButton?
    private var dragOrder: [ClientProduct]?
    private weak var editor: DockEditor?
    weak var presenter: UIViewController?
    var select: ((ClientProduct) -> Void)?
    var selected: ClientProduct = .bot {
        didSet {
            guard selected != oldValue else { return }
            configureMenu()
            syncSelection()
        }
    }

    override init(frame: CGRect) {
        super.init(frame: frame)
        for raw in UserDefaults.standard.stringArray(forKey: storageKey) ?? [] {
            if let id = ClientProduct(rawValue: raw), !pinned.contains(id) { pinned.append(id) }
        }
        if !pinned.contains(.bot) { pinned.insert(.bot, at: 0) }
        addSubview(launcher)
        addSubview(bar)
        bar.accessibilityTraits = .tabBar
        // 退回公开玻璃时，镜片垫在图标下方，图标保持清晰并放大。透明玻璃在纯白底上没有可折射的内容，会完全看不见，所以用常规材质；不设材质时不显示。
        lens.cornerConfiguration = .capsule()
        lens.isUserInteractionEnabled = false
        lens.accessibilityElementsHidden = true
        if liquid == nil { bar.addSubview(lens) }
        for id in ClientProduct.allCases {
            let button = DockButton()
            trackPress(button)
            button.accessibilityLabel = id.title
            button.addAction(touchAction(.selection) { [weak self] _ in self?.activate(id) }, for: .primaryActionTriggered)
            items[id] = button
            bar.addSubview(button)
        }
        trackPress(more)
        more.accessibilityLabel = "模块"
        more.accessibilityHint = "打开模块菜单"
        more.tintColor = .label
        more.setPreferredSymbolConfiguration(.init(pointSize: 22, weight: .semibold), forImageIn: .normal)
        more.addAction(touchAction { [weak self] _ in
            guard let self else { return }
            if let editor { editor.dismiss(animated: true) }
            else { launcher.performPrimaryAction() }
        }, for: .primaryActionTriggered)
        bar.addSubview(more)
        if let liquid {
            // 系统透镜盖在图标上方，抬起时由系统折射并放大下方图标。静止底色设为透明，放下后再隐藏。
            liquid.restingBackgroundColor = .clear
            liquid.setWarpsContentBelow(true)
            liquid.isUserInteractionEnabled = false
            liquid.accessibilityElementsHidden = true
            liquid.isHidden = true
            bar.addSubview(liquid)
        }
        slide.addTarget(self, action: #selector(scrub))
        slide.maximumNumberOfTouches = 1
        slide.delegate = self
        bar.addGestureRecognizer(slide)
        enableDragging(bar)
        bar.addInteraction(UIDropInteraction(delegate: self))
        prepareImages()
        refreshItems(animated: false)
        registerForTraitChanges([UITraitUserInterfaceStyle.self, UITraitDisplayScale.self]) { (dock: ModuleDock, _: UITraitCollection) in
            dock.prepareImages()
            dock.configureMenu()
            dock.syncSelection()
        }
        NotificationCenter.default.addObserver(self, selector: #selector(reset), name: UIApplication.willResignActiveNotification, object: nil)
    }
    required init?(coder: NSCoder) { nil }

    private func prepareImages() {
        for id in ClientProduct.allCases {
            let size: CGFloat = id == .bot ? 29 : 25
            guard let original = id.logo else { continue }
            let thumb = original.preparingThumbnail(of: CGSize(width: size, height: size)) ?? original
            let image = thumb.cgImage.map { UIImage(cgImage: $0, scale: CGFloat($0.width) / size, orientation: .up) } ?? thumb
            images[id] = image.withRenderingMode(.alwaysOriginal)
            items[id]?.setImage(images[id], for: .normal)
        }
    }

    private func refreshItems(animated: Bool) {
        reset()
        let previous = buttons
        buttons = pinned.compactMap { items[$0] } + [more]
        for (id, item) in items {
            item.isUserInteractionEnabled = pinned.contains(id)
            if !previous.contains(item) { item.alpha = 0 }
        }
        bar.accessibilityElements = buttons
        configureMenu()
        configureAccessibility()
        // 新图标在终点淡入，原有按钮只移动一次，收纳菜单始终锚定末项。
        for (index, button) in buttons.enumerated() where !previous.contains(button) {
            place(button, at: index)
        }
        setNeedsLayout()
        let update = {
            self.layoutIfNeeded()
            self.syncSelection()
        }
        if animated && !UIAccessibility.isReduceMotionEnabled {
            UIView.animate(withDuration: 0.25, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction], animations: update)
        } else { update() }
    }

    private func syncSelection() {
        // 未固定的当前模块借用收纳入口展示标识，不改动保存的排列。
        let stored = !pinned.contains(selected)
        let current: UIButton? = stored ? more : items[selected]
        // 按下或横滑时镜片上的图标恢复原色并放大，松手后回到当前页面的明暗。
        let focused = hovered.flatMap { buttons.indices.contains($0) ? buttons[$0] : nil } ?? pressed
        // 系统透镜自己放大下方内容，不再叠加缩放。
        let magnify = UIAccessibility.isReduceMotionEnabled || liquid != nil ? CGAffineTransform.identity : CGAffineTransform(scaleX: 1.15, y: 1.15)
        more.setImage(stored ? images[selected] ?? grid : grid, for: .normal)
        more.accessibilityValue = stored ? selected.title : nil
        for button in Array(items.values) + [more] {
            let active = button === current
            button.alpha = !button.isUserInteractionEnabled ? 0 : active || button === focused ? 1 : 0.48
            button.transform = button === focused ? magnify : .identity
            button.accessibilityTraits = active ? [.button, .selected] : .button
        }
    }

    private func activate(_ id: ClientProduct) {
        if let editor { editor.dismiss(animated: true) { [weak self] in self?.select?(id) } }
        else { select?(id) }
    }

    private func configureMenu() {
        let modules = ClientProduct.allCases.filter { !pinned.contains($0) }
        var rows: [UIMenuElement] = []
        // 使用原生菜单的横排分组，菜单位置、材质、转场和点外部关闭都由系统处理。
        let columns = modules.count == 4 ? 2 : 3
        for i in stride(from: 0, to: modules.count, by: columns) {
            let actions = modules[i..<min(i + columns, modules.count)].map { id in
                touchAction(.selection, title: id.title, image: images[id], state: id == selected ? .on : .off) { [weak self] _ in
                    self?.activate(id)
                }
            }
            let group = UIMenu(options: .displayInline, children: actions)
            group.preferredElementSize = .medium
            rows.append(group)
        }
        rows.append(touchAction(title: "编辑底栏", image: icon("slider.horizontal.3")) { [weak self] _ in self?.edit() })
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
            item?.accessibilityHint = pinned.count > 1 ? "长按拖动以调整位置" : nil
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

    private var step: CGFloat { min(88, bar.bounds.width / CGFloat(max(1, buttons.count))) }

    private func buttonFrame(_ index: Int) -> CGRect {
        let x = bar.bounds.midX + (CGFloat(index) - CGFloat(buttons.count) / 2) * step
        return CGRect(x: x, y: 0, width: step, height: bar.bounds.height)
    }

    /// 图标横滑时会放大，按尺寸和中心摆放，避免在变换下设置 frame。
    private func place(_ button: UIButton, at index: Int) {
        let frame = buttonFrame(index)
        button.bounds.size = frame.size
        button.center = CGPoint(x: frame.midX, y: frame.midY)
    }

    private var lensSize: CGSize { CGSize(width: max(0, min(70, step - 4)), height: 40) }

    override func layoutSubviews() {
        super.layoutSubviews()
        let safe = bounds.inset(by: safeAreaInsets)
        let width = min(max(0, safe.width - 16), 560)
        bar.frame = CGRect(x: safe.midX - width / 2, y: safe.maxY - 52, width: width, height: 48)
        for (i, button) in buttons.enumerated() { place(button, at: i) }
        launcher.frame = CGRect(x: bar.frame.minX + more.center.x - 22, y: bar.frame.minY - 42, width: 44, height: 32)
    }

    override func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        guard gestureRecognizer === slide else { return super.gestureRecognizerShouldBegin(gestureRecognizer) }
        let velocity = slide.velocity(in: bar)
        return editor == nil && abs(velocity.x) > abs(velocity.y)
    }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        buttons.contains { $0.frame.contains(touch.location(in: bar)) }
    }

    @objc private func scrub() {
        let point = slide.location(in: bar)
        switch slide.state {
        case .began, .changed:
            guard let first = buttons.first, let last = buttons.last else { return }
            let index = slot(at: point)
            if hovered != index {
                TouchFeedback.play(.selection)
                hovered = index
                animateLens(syncSelection)
            }
            let x = min(last.center.x, max(first.center.x, point.x))
            moveLens(to: CGPoint(x: x, y: bar.bounds.midY), velocity: slide.velocity(in: bar).x)
        case .ended:
            let index = slot(at: point)
            let target = buttons[index]
            let inside = hovered != nil && buttonFrame(index).insetBy(dx: 0, dy: -16).contains(point)
            hideLens(settlingAt: inside ? target.center.x : nil)
            if inside { target.performPrimaryAction() }
        default: reset()
        }
    }

    private func trackPress(_ button: UIButton) {
        button.addAction(UIAction { [weak self] action in
            guard let button = action.sender as? UIButton else { return }
            self?.press(button, true)
        }, for: [.touchDown, .touchDragEnter])
        button.addAction(UIAction { [weak self] action in
            guard let button = action.sender as? UIButton else { return }
            self?.press(button, false)
        }, for: [.touchDragExit, .touchUpInside, .touchUpOutside, .touchCancel])
    }

    /// 按下即在该图标处凝结镜片，轻点也至少停留一瞬。横滑识别时按钮会先收到取消，延后再判断，由横滑接着驱动，避免镜片闪一下。
    private func press(_ button: UIButton, _ down: Bool) {
        if down {
            guard hovered == nil, buttons.contains(button) else { return }
            pressed = button
            animateLens(syncSelection)
            moveLens(to: button.center, velocity: 0)
        } else {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.12) { [weak self] in
                guard let self, pressed === button, hovered == nil, !(button.isTracking && button.isTouchInside) else { return }
                hideLens(settlingAt: nil)
            }
        }
    }

    private func animateLens(_ changes: @escaping () -> Void) {
        if UIAccessibility.isReduceMotionEnabled {
            UIView.animate(withDuration: 0.2, delay: 0, options: [.beginFromCurrentState, .allowUserInteraction], animations: changes)
        } else {
            UIView.animate(springDuration: 0.32, bounce: 0.3, options: [.beginFromCurrentState, .allowUserInteraction], animations: changes)
        }
    }

    /// 系统透镜首次移动时抬起，之后跟手。公开玻璃首次移动时由系统动画凝结，之后弹性跟手；快速横滑按速度拉长、略压扁，停下后回弹。
    private func moveLens(to center: CGPoint, velocity: CGFloat) {
        let size = lensSize
        if let liquid {
            // 系统透镜按自身位移计算形变，这里只让它准确跟手，不叠加拉伸和弹簧。
            if !lensShown {
                lensShown = true
                liquid.layer.removeAllAnimations()
                liquid.bounds.size = size
                liquid.center = center
                liquid.isHidden = false
                liquid.setLifted(true, animated: !UIAccessibility.isReduceMotionEnabled, alongsideAnimations: nil, completion: nil)
            } else {
                liquid.center = center
            }
            return
        }
        guard lensShown else {
            lensShown = true
            lens.layer.removeAllAnimations()
            UIView.performWithoutAnimation {
                lens.center = center
                lens.bounds.size = UIAccessibility.isReduceMotionEnabled ? size : CGSize(width: size.width * 0.7, height: size.height * 0.7)
            }
            animateLens {
                self.lens.effect = UIGlassEffect(style: .regular)
                self.lens.bounds.size = size
            }
            return
        }
        guard !UIAccessibility.isReduceMotionEnabled else {
            lens.center = center
            return
        }
        let stretch = min(0.3, abs(velocity) / 2400)
        animateLens {
            self.lens.center = center
            self.lens.bounds.size = CGSize(width: size.width * (1 + stretch), height: size.height * (1 - stretch * 0.3))
        }
        // 手指停住时不再有移动事件，延后把拉伸收回原尺寸。
        NSObject.cancelPreviousPerformRequests(withTarget: self, selector: #selector(relaxLens), object: nil)
        if stretch > 0 { perform(#selector(relaxLens), with: nil, afterDelay: 0.08) }
    }

    @objc private func relaxLens() {
        guard lensShown else { return }
        animateLens { self.lens.bounds.size = self.lensSize }
    }

    /// 松手时镜片吸附到目标图标并由系统动画化开，取消时原地化开。
    private func hideLens(settlingAt x: CGFloat?) {
        dragOrder = nil
        NSObject.cancelPreviousPerformRequests(withTarget: self, selector: #selector(relaxLens), object: nil)
        guard hovered != nil || pressed != nil || lensShown else { return }
        hovered = nil
        pressed = nil
        lensShown = false
        if let liquid {
            animateLens {
                if let x { liquid.center.x = x }
                self.syncSelection()
            }
            liquid.setLifted(false, animated: !UIAccessibility.isReduceMotionEnabled, alongsideAnimations: nil) { [weak self] _ in
                // 放下动画结束前又被按下时保持显示。
                guard let self, !lensShown else { return }
                liquid.isHidden = true
            }
            return
        }
        let size = lensSize
        animateLens {
            if let x { self.lens.center.x = x }
            self.lens.bounds.size = size
            self.lens.effect = nil
            self.syncSelection()
        }
    }

    private func commit(_ next: [ClientProduct]) {
        guard next != pinned, next.contains(.bot), Set(next).count == next.count else { return }
        TouchFeedback.play(.selection)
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
        buttons.indices.min { abs(buttons[$0].center.x - point.x) < abs(buttons[$1].center.x - point.x) } ?? pinned.count
    }

    func dragInteraction(_ interaction: UIDragInteraction, sessionIsRestrictedToDraggingApplication session: UIDragSession) -> Bool { true }
    func dragInteraction(_ interaction: UIDragInteraction, itemsForBeginning session: UIDragSession) -> [UIDragItem] {
        let id: ClientProduct?
        if interaction.view === bar {
            let index = slot(at: session.location(in: bar))
            guard hovered == nil, pinned.indices.contains(index),
                  buttons[index].frame.contains(session.location(in: bar)) else { return [] }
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
    @objc private func reset() { hideLens(settlingAt: nil) }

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
            TouchFeedback.play(.selection)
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
        let done = UIButton(configuration: .plain(), primaryAction: touchAction(title: "完成") { [weak self] _ in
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
