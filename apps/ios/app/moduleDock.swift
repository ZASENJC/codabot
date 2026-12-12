import UIKit

extension ClientProduct {
    var logo: UIImage? {
        UIImage(named: "module" + rawValue.prefix(1).uppercased() + rawValue.dropFirst())
    }
}

private final class DockButton: UIButton {
    let product: ClientProduct?
    let inGrid: Bool
    private let logo = UIImageView()
    private let label = UILabel()
    private let selectedBackground = UIView()

    init(_ product: ClientProduct?, grid: Bool) {
        self.product = product
        self.inGrid = grid
        super.init(frame: .zero)
        accessibilityLabel = product?.title ?? "模块"
        selectedBackground.backgroundColor = UIColor.label.withAlphaComponent(0.11)
        selectedBackground.layer.cornerCurve = .continuous
        logo.image = product == nil ? icon("circle.grid.2x2")?.applyingSymbolConfiguration(.init(pointSize: 23, weight: .semibold)) : nil
        if product == nil { logo.preferredSymbolConfiguration = .init(pointSize: 23, weight: .semibold) }
        logo.contentMode = .scaleAspectFit
        logo.tintColor = .label
        label.text = product?.title
        label.textAlignment = .center
        label.font = .preferredFont(forTextStyle: .subheadline)
        label.adjustsFontForContentSizeCategory = true
        label.adjustsFontSizeToFitWidth = true
        label.minimumScaleFactor = 0.7
        for part in [selectedBackground, logo, label] { part.isUserInteractionEnabled = false; addSubview(part) }
        label.isHidden = !grid
        selectedBackground.isHidden = true
    }
    required init?(coder: NSCoder) { nil }
    override func layoutSubviews() {
        super.layoutSubviews()
        let size: CGFloat = inGrid ? 38 : product == .bot ? 29 : 24
        let w = inGrid ? bounds.width - 8 : min(70, bounds.width - 4)
        let h: CGFloat = inGrid ? bounds.height - 6 : 44
        selectedBackground.frame = CGRect(x: bounds.midX - w / 2, y: bounds.midY - h / 2, width: w, height: h)
        selectedBackground.layer.cornerRadius = inGrid ? 22 : h / 2
        logo.frame = CGRect(x: bounds.midX - size / 2, y: bounds.midY - size / 2 - (inGrid ? 12 : 0), width: size, height: size)
        label.frame = CGRect(x: 4, y: bounds.midY + 10, width: bounds.width - 8, height: 26)
    }
    func install(_ image: UIImage?) { logo.image = image }
    var image: UIImage? { logo.image }

    func update(selected: Bool, held: Bool) {
        selectedBackground.isHidden = !inGrid || !selected
        logo.alpha = held ? 0.15 : inGrid || selected ? 1 : 0.54
        label.alpha = held ? 0.28 : 1
        if selected { accessibilityTraits.insert(.selected) } else { accessibilityTraits.remove(.selected) }
    }
    override var isHighlighted: Bool {
        didSet { transform = isHighlighted ? CGAffineTransform(scaleX: 0.93, y: 0.93) : .identity }
    }
}

/// 仅管理入口布局。选中模块后的连接、权限校验和导航仍交由应用容器。
final class ModuleDock: UIView, UIGestureRecognizerDelegate {
    static let height: CGFloat = 58
    private let storageKey = "coda.ios.pinnedModules"
    private var pinned: [ClientProduct] = []
    private var preview: [ClientProduct]?
    private var held: ClientProduct?
    private var expanded = false
    private let background = UIControl()
    private let tray = UIView()
    private let heading = UILabel()
    private let hint = UILabel()
    private let grip = UIView()
    private let bar = UIView()
    private let glass: UIVisualEffectView = {
        let effect = UIGlassEffect(style: .clear)
        effect.isInteractive = true
        return UIVisualEffectView(effect: effect)
    }()
    private let lensTouch = UIControl()
    private var tracking: DockButton?
    private var sliding = false
    private let slide = UIPanGestureRecognizer()
    private let launcher = DockButton(nil, grid: false)
    private var buttons: [ClientProduct: DockButton] = [:]
    private var cells: [ClientProduct: DockButton] = [:]
    private let ghost = UIImageView()
    private let haptic = UISelectionFeedbackGenerator()
    var select: ((ClientProduct) -> Void)?
    var selected: ClientProduct = .bot { didSet { setExpanded(false); setNeedsLayout() } }

    override init(frame: CGRect) {
        super.init(frame: frame)
        for value in UserDefaults.standard.stringArray(forKey: storageKey) ?? [] {
            if let p = ClientProduct(rawValue: value), !pinned.contains(p) { pinned.append(p) }
        }
        if !pinned.contains(.bot) { pinned.insert(.bot, at: 0) }
        background.addAction(UIAction { [weak self] _ in self?.setExpanded(false) }, for: .touchUpInside)
        background.backgroundColor = UIColor.black.withAlphaComponent(0.16)
        background.isAccessibilityElement = false
        addSubview(background)
        addSubview(tray)
        tray.backgroundColor = .secondarySystemGroupedBackground
        tray.layer.cornerRadius = 32
        tray.layer.cornerCurve = .continuous
        tray.layer.shadowColor = UIColor.black.cgColor
        tray.layer.shadowRadius = 14
        tray.layer.shadowOpacity = 0.12
        tray.layer.shadowOffset = CGSize(width: 0, height: 4)
        heading.text = "模块"
        heading.font = .preferredFont(forTextStyle: .headline)
        heading.accessibilityTraits = .header
        hint.font = .preferredFont(forTextStyle: .footnote)
        hint.textColor = .secondaryLabel
        hint.numberOfLines = 0
        for label in [heading, hint] {
            label.adjustsFontForContentSizeCategory = true
            tray.addSubview(label)
        }
        grip.backgroundColor = .tertiaryLabel
        grip.layer.cornerRadius = 2
        tray.addSubview(grip)
        addSubview(bar)
        glass.cornerConfiguration = .capsule()
        glass.clipsToBounds = true
        glass.contentView.backgroundColor = UIColor.label.withAlphaComponent(0.055)
        glass.accessibilityElementsHidden = true
        lensTouch.frame = glass.contentView.bounds
        lensTouch.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        glass.contentView.addSubview(lensTouch)
        lensTouch.addTarget(self, action: #selector(pressLens), for: .touchDown)
        lensTouch.addTarget(self, action: #selector(activateLens), for: .touchUpInside)
        lensTouch.addTarget(self, action: #selector(lift), for: [.touchUpOutside, .touchCancel])
        for id in ClientProduct.allCases {
            let button = DockButton(id, grid: false)
            let cell = DockButton(id, grid: true)
            for control in [button, cell] {
                control.addAction(UIAction { [weak self] _ in
                    guard let self, held == nil else { return }
                    setExpanded(false)
                    select?(id)
                }, for: .touchUpInside)
            }
            buttons[id] = button
            cells[id] = cell
            bar.addSubview(button)
            tray.addSubview(cell)
        }
        launcher.addAction(UIAction { [weak self] _ in
            guard let self else { return }
            setExpanded(!expanded)
        }, for: .touchUpInside)
        bar.addSubview(launcher)
        // 静止时保留图标清晰度，滑动时玻璃越过图标，系统按手指位置采样和折射。
        bar.insertSubview(glass, at: 0)
        prepareImages()
        registerForTraitChanges([UITraitUserInterfaceStyle.self, UITraitDisplayScale.self]) { (dock: ModuleDock, _: UITraitCollection) in
            dock.prepareImages()
        }
        for button in Array(buttons.values) + [launcher] {
            button.addTarget(self, action: #selector(press), for: .touchDown)
            button.addTarget(self, action: #selector(lift), for: [.touchUpInside, .touchUpOutside, .touchCancel])
        }
        slide.addTarget(self, action: #selector(scrub))
        slide.maximumNumberOfTouches = 1
        slide.delegate = self
        bar.addGestureRecognizer(slide)
        ghost.contentMode = .scaleAspectFit
        ghost.isHidden = true
        ghost.layer.shadowOpacity = 0.22
        ghost.layer.shadowOffset = CGSize(width: 0, height: 5)
        ghost.layer.shadowRadius = 10
        addSubview(ghost)
        let hold = UILongPressGestureRecognizer(target: self, action: #selector(drag))
        hold.minimumPressDuration = 0.34
        hold.allowableMovement = 18
        hold.delegate = self
        addGestureRecognizer(hold)
        let swipe = UISwipeGestureRecognizer(target: self, action: #selector(close))
        swipe.direction = .down
        swipe.delegate = self
        tray.addGestureRecognizer(swipe)
        tray.isHidden = true
        background.isHidden = true
        configureActions()
        NotificationCenter.default.addObserver(self, selector: #selector(reset), name: UIApplication.didEnterBackgroundNotification, object: nil)
    }
    required init?(coder: NSCoder) { nil }

    private func prepareImages() {
        // 原图同时用于大头像。底栏和网格共用解码后的缩略图，打开时不创建大纹理。
        let edge: CGFloat = 48
        for id in ClientProduct.allCases {
            let image = id.logo
            let prepared = image?.preparingThumbnail(of: CGSize(width: edge, height: edge)) ?? image
            cells[id]?.install(prepared)
            buttons[id]?.install(prepared)
        }
    }

    private func configureActions() {
        for id in ClientProduct.allCases {
            let item = buttons[id]
            item?.accessibilityHint = "长按拖动以调整位置"
            var actions: [UIAccessibilityCustomAction] = []
            if let position = pinned.firstIndex(of: id) {
                for offset in [-1, 1] where pinned.indices.contains(position + offset) {
                    actions.append(UIAccessibilityCustomAction(name: offset < 0 ? "向左移" : "向右移") { [weak self] _ in
                        guard let self else { return false }
                        var next = pinned
                        guard let position = next.firstIndex(of: id), next.indices.contains(position + offset) else { return false }
                        next.swapAt(position, position + offset)
                        commit(next)
                        return true
                    })
                }
                if id != .bot {
                    actions.append(UIAccessibilityCustomAction(name: "移回模块栏") { [weak self] _ in
                        guard let self else { return false }
                        commit(pinned.filter { $0 != id })
                        return true
                    })
                }
            }
            item?.accessibilityCustomActions = actions
            cells[id]?.accessibilityHint = "长按拖到底栏固定"
            cells[id]?.accessibilityCustomActions = [UIAccessibilityCustomAction(name: "固定到底栏") { [weak self] _ in
                guard let self, !pinned.contains(id) else { return false }
                commit(pinned + [id])
                return true
            }]
        }
    }

    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        expanded || held != nil || bar.frame.contains(point)
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        let safe = bounds.inset(by: safeAreaInsets)
        let width = min(530, max(0, safe.width - 24))
        let ids = preview ?? pinned
        let barWidth = min(width, CGFloat(ids.count + 1) * 82 + 8)
        bar.frame = CGRect(x: safe.midX - barWidth / 2, y: safe.maxY - Self.height, width: barWidth, height: Self.height)
        background.frame = bounds
        let inset: CGFloat = 6
        let w = min(74, max(0, (barWidth - inset * 2) / CGFloat(ids.count + 1)))
        let step = (barWidth - inset * 2 - w) / CGFloat(max(1, ids.count))
        for (id, button) in buttons {
            button.isHidden = !ids.contains(id)
            if let i = ids.firstIndex(of: id) {
                button.frame = CGRect(x: inset + CGFloat(i) * step, y: 0, width: w, height: Self.height)
                button.update(selected: selected == id && !expanded, held: held == id)
            }
        }
        launcher.frame = CGRect(x: barWidth - inset - w, y: 0, width: w, height: Self.height)
        launcher.update(selected: expanded || !ids.contains(selected), held: false)
        launcher.accessibilityValue = expanded ? "已展开" : ids.contains(selected) ? nil : selected.title
        if !sliding && tracking == nil { positionGlass(over: selectedButton, pressing: false) }
        let others = ClientProduct.allCases.filter { !pinned.contains($0) }
        let columns = width >= 432 || safe.height < 396 ? 4 : 2
        let rows = (others.count + columns - 1) / columns
        let cellWidth = (width - 24) / CGFloat(columns)
        let cellHeight: CGFloat = 88
        hint.text = others.isEmpty ? "所有模块均已固定。将底栏图标拖回这里即可收纳。" : "长按拖到底栏固定，拖回这里即可收纳。"
        let hintHeight = hint.sizeThatFits(CGSize(width: width - 48, height: .greatestFiniteMagnitude)).height
        let headerHeight = max(28, heading.intrinsicContentSize.height)
        let gridY = 30 + headerHeight
        let bottom = gridY + cellHeight * CGFloat(rows)
        let height = bottom + hintHeight + 30
        let target = CGRect(x: 0, y: 0, width: width, height: height)
        if target != tray.bounds {
            tray.bounds = target
            tray.layer.shadowPath = UIBezierPath(roundedRect: target, cornerRadius: 32).cgPath
        }
        tray.center = CGPoint(x: safe.midX, y: bar.frame.minY - 6 - height / 2)
        grip.frame = CGRect(x: width / 2 - 17, y: 8, width: 34, height: 4)
        heading.frame = CGRect(x: 23, y: 21, width: width - 46, height: headerHeight)
        hint.frame = CGRect(x: 23, y: bottom + 7, width: width - 46, height: hintHeight)
        for (id, cell) in cells {
            cell.isHidden = !others.contains(id)
            if let i = others.firstIndex(of: id) {
                cell.frame = CGRect(x: 12 + CGFloat(i % columns) * cellWidth, y: gridY + CGFloat(i / columns) * cellHeight,
                                    width: cellWidth, height: cellHeight)
                cell.update(selected: selected == id, held: held == id)
            }
        }
    }

    @objc private func close() { if held == nil { setExpanded(false) } }
    override func accessibilityPerformEscape() -> Bool {
        guard expanded else { return false }
        reset()
        return true
    }

    private func setExpanded(_ value: Bool) {
        guard expanded != value else { return }
        expanded = value
        background.isHidden = false
        tray.isHidden = false
        setNeedsLayout()
        if !sliding { animateGlass(nil) }
        let rest = CGAffineTransform(translationX: 12, y: 29).scaledBy(x: 0.92, y: 0.92)
        let reduce = UIAccessibility.isReduceMotionEnabled
        if value { tray.transform = reduce ? .identity : rest; tray.alpha = 0; background.alpha = 0 }
        UIView.animate(withDuration: reduce ? 0.12 : 0.28, delay: 0, usingSpringWithDamping: 0.94, initialSpringVelocity: 0,
                       options: [.allowUserInteraction, .beginFromCurrentState]) {
            self.tray.transform = value || reduce ? .identity : rest
            self.tray.alpha = value ? 1 : 0
            self.background.alpha = value ? 1 : 0
        } completion: { [weak self] _ in
            guard let self, expanded == value else { return }
            tray.isHidden = !value
            background.isHidden = !value
            UIAccessibility.post(notification: .layoutChanged, argument: value ? heading : launcher)
        }
    }

    private func commit(_ next: [ClientProduct]) {
        guard next.contains(.bot), Set(next).count == next.count else { return }
        pinned = next
        UserDefaults.standard.set(next.map(\.rawValue), forKey: storageKey)
        configureActions()
        setNeedsLayout()
    }

    private var selectedButton: DockButton {
        if !expanded, let button = buttons[selected], !button.isHidden { return button }
        return launcher
    }

    private func positionGlass(over button: DockButton, pressing: Bool, x: CGFloat? = nil) {
        let w = min(70, max(44, button.bounds.width - 4))
        glass.bounds = CGRect(x: 0, y: 0, width: w, height: 44)
        glass.center = CGPoint(x: x ?? button.center.x, y: bar.bounds.midY)
        glass.transform = pressing && !UIAccessibility.isReduceMotionEnabled ? CGAffineTransform(scaleX: 1.10, y: 1.14) : .identity
    }
    private func animateGlass(_ focus: DockButton?) {
        tracking = focus
        if !sliding { bar.sendSubviewToBack(glass) }
        let target = focus ?? selectedButton
        UIView.animate(withDuration: UIAccessibility.isReduceMotionEnabled ? 0.08 : 0.29,
                       delay: 0, usingSpringWithDamping: 0.82, initialSpringVelocity: 0,
                       options: [.beginFromCurrentState, .allowUserInteraction]) {
            self.positionGlass(over: target, pressing: focus != nil)
        }
    }

    @objc private func pressLens() { press(selectedButton) }
    @objc private func activateLens() {
        if !sliding && held == nil { selectedButton.sendActions(for: .touchUpInside) }
        lift()
    }

    @objc private func press(_ button: DockButton) {
        guard held == nil else { return }
        animateGlass(button)
    }
    @objc private func lift() {
        guard !sliding else { return }
        animateGlass(nil)
    }
    @objc private func scrub(_ gesture: UIPanGestureRecognizer) {
        guard held == nil else { return }
        let p = gesture.location(in: bar)
        let visible = pinned.compactMap { buttons[$0] } + [launcher]
        guard let first = visible.first, let nearest = visible.min(by: { abs($0.center.x - p.x) < abs($1.center.x - p.x) }) else { return }
        switch gesture.state {
        case .began, .changed:
            if !sliding { bar.bringSubviewToFront(glass) }
            sliding = true
            if tracking !== nearest { haptic.selectionChanged() }
            tracking = nearest
            let x = max(first.center.x, min(launcher.center.x, p.x))
            positionGlass(over: nearest, pressing: true, x: x)
            for button in visible { button.update(selected: button === nearest, held: false) }
        case .ended, .cancelled, .failed:
            sliding = false
            if gesture.state == .ended && bar.bounds.insetBy(dx: -25, dy: -26).contains(p) {
                nearest.sendActions(for: .touchUpInside)
            }
            animateGlass(nil)
            setNeedsLayout()
        default: break
        }
    }

    private func item(at point: CGPoint) -> ClientProduct? {
        for b in Array(cells.values) + Array(buttons.values) where !b.isHidden && (!b.inGrid || expanded) {
            if b.bounds.contains(b.convert(point, from: self)) { return b.product }
        }
        return nil
    }
    override func gestureRecognizerShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
        if recognizer === slide {
            let speed = slide.velocity(in: bar)
            return held == nil && abs(speed.x) > abs(speed.y)
        }
        if !(recognizer is UILongPressGestureRecognizer) { return held == nil }
        guard let id = item(at: recognizer.location(in: self)) else { return false }
        return id != .bot || pinned.count > 1
    }

    @objc private func reset() {
        tracking = nil
        sliding = false
        bar.sendSubviewToBack(glass)
        held = nil
        ghost.isHidden = true
        preview = nil
        setExpanded(false)
        setNeedsLayout()
    }

    @objc private func drag(_ recognizer: UILongPressGestureRecognizer) {
        let point = recognizer.location(in: self)
        switch recognizer.state {
        case .began:
            guard let id = item(at: point) else { return }
            held = id
            animateGlass(nil)
            ghost.image = buttons[id]?.image
            ghost.bounds.size = CGSize(width: 44, height: 44)
            ghost.center = CGPoint(x: point.x, y: point.y - 30)
            ghost.isHidden = false
            setExpanded(true)
            setNeedsLayout()
            UIImpactFeedbackGenerator(style: .medium).impactOccurred()
        case .changed, .ended:
            guard let id = held else { return }
            ghost.center = CGPoint(x: point.x, y: point.y - 30)
            var next = pinned.filter { $0 != id }
            if bar.frame.insetBy(dx: -16, dy: -9).contains(point) {
                let span = max(1, launcher.frame.minX - 4)
                let ratio = bar.convert(point, from: self).x / span
                let slot = min(next.count, max(0, Int(ratio * CGFloat(next.count + 1))))
                next.insert(id, at: slot)
            } else if id == .bot || !tray.frame.contains(point) {
                next = pinned
            }
            if recognizer.state == .ended {
                commit(next)
                reset()
                return
            }
            if preview != next {
                preview = next
                haptic.selectionChanged()
                setNeedsLayout()
                UIView.animate(withDuration: UIAccessibility.isReduceMotionEnabled ? 0 : 0.18,
                               delay: 0, options: [.beginFromCurrentState, .allowUserInteraction]) { self.layoutIfNeeded() }
            }
        case .cancelled, .failed: reset()
        default: break
        }
    }
}
