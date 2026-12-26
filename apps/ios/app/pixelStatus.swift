import UIKit

/// 逐帧数据由 @coda/tokens 的状态图标生成。最后一帧专供减弱动态效果。
private final class PixelIcon: UIView {
    struct Sequence: Decodable {
        let frames: Data
        let light: [Int]
        let dark: [Int]
        let interval: Int
        let duration: Int
    }
    private static let frames: [String: Sequence] = {
        guard let url = Bundle.main.url(forResource: "pixelFrames", withExtension: "json"),
              let data = try? Data(contentsOf: url) else { return [:] }
        return (try? JSONDecoder().decode([String: Sequence].self, from: data)) ?? [:]
    }()
    private var timer: Task<Void, Never>?
    private var index = 0
    private var palette: [UIColor] = []
    private var sequence: Sequence?
    var kind: PixelStatusKind? {
        didSet { if kind != oldValue { refresh() } }
    }

    override init(frame: CGRect) {
        super.init(frame: frame)
        isOpaque = false
        isAccessibilityElement = false
        contentMode = .redraw
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (icon: PixelIcon, _: UITraitCollection) in icon.refresh() }
        for name in [UIAccessibility.reduceMotionStatusDidChangeNotification, UIApplication.didEnterBackgroundNotification,
                     UIApplication.didBecomeActiveNotification] {
            NotificationCenter.default.addObserver(self, selector: #selector(refresh), name: name, object: nil)
        }
    }
    required init?(coder: NSCoder) { nil }
    deinit { timer?.cancel() }
    override var intrinsicContentSize: CGSize { CGSize(width: 15, height: 15) }
    override func didMoveToWindow() { super.didMoveToWindow(); refresh() }

    @objc private func refresh() {
        timer?.cancel()
        guard let kind, let s = Self.frames[kind.rawValue], window != nil else { sequence = nil; return }
        sequence = s
        let colors = traitCollection.userInterfaceStyle == .dark ? s.dark : s.light
        palette = colors.map { hex in
            UIColor(red: CGFloat((hex >> 16) & 255) / 255, green: CGFloat((hex >> 8) & 255) / 255,
                    blue: CGFloat(hex & 255) / 255, alpha: 1)
        }
        index = s.frames.count / 25 - 1
        setNeedsDisplay()
        guard !UIAccessibility.isReduceMotionEnabled, UIApplication.shared.applicationState == .active else { return }
        let epoch = CACurrentMediaTime()
        timer = Task { [weak self] in
            while !Task.isCancelled, self != nil {
                self?.index = (Int((CACurrentMediaTime() - epoch) * 1000) % s.duration) / s.interval
                self?.setNeedsDisplay()
                try? await Task.sleep(for: .milliseconds(s.interval))
            }
        }
    }

    override func draw(_ rect: CGRect) {
        guard let s = sequence, let c = UIGraphicsGetCurrentContext() else { return }
        c.setShouldAntialias(false)
        c.scaleBy(x: bounds.width / 15, y: bounds.height / 15)
        for i in 0..<25 {
            let value = Int(s.frames[index * 25 + i])
            let tone = (value & 7) - 1
            guard palette.indices.contains(tone) else { continue }
            let square = CGRect(x: i % 5 * 3, y: i / 5 * 3, width: 3, height: 3)
            let color = palette[tone].withAlphaComponent(CGFloat(value >> 4) / 15).cgColor
            if value & 8 == 0 {
                c.setFillColor(color)
                c.fill(square)
            } else {
                c.setStrokeColor(color)
                c.stroke(square.insetBy(dx: 0.45, dy: 0.45), width: 0.7)
            }
        }
    }
}

final class ProgressLine: UIStackView {
    private let pixel = PixelIcon()
    private let text = UILabel()
    override init(frame: CGRect) {
        super.init(frame: frame)
        axis = .horizontal
        spacing = 8
        alignment = .center
        isLayoutMarginsRelativeArrangement = true
        directionalLayoutMargins = .init(top: 3, leading: 12, bottom: 3, trailing: 12)
        pixel.setContentHuggingPriority(.required, for: .horizontal)
        pixel.setContentCompressionResistancePriority(.required, for: .horizontal)
        text.font = .preferredFont(forTextStyle: .footnote)
        text.textColor = .secondaryLabel
        text.adjustsFontForContentSizeCategory = true
        text.numberOfLines = 2
        addArrangedSubview(pixel)
        addArrangedSubview(text)
        // 这一行浮在消息上方，垫上页面底色，正文滑到下面时不叠字。
        text.setContentHuggingPriority(.required, for: .horizontal)
        addArrangedSubview(UIView())
        let backing = UIView()
        backing.backgroundColor = .systemBackground.withAlphaComponent(0.92)
        backing.layer.cornerRadius = 10
        backing.translatesAutoresizingMaskIntoConstraints = false
        insertSubview(backing, at: 0)
        NSLayoutConstraint.activate([
            backing.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 4),
            backing.trailingAnchor.constraint(equalTo: text.trailingAnchor, constant: 8),
            backing.topAnchor.constraint(equalTo: topAnchor), backing.bottomAnchor.constraint(equalTo: bottomAnchor)
        ])
        isHidden = true
    }
    required init(coder: NSCoder) { super.init(coder: coder) }
    func show(_ message: String, _ phase: PixelStatusKind?) {
        let mode = message.isEmpty ? nil : phase
        guard text.text != message || pixel.kind != mode else { return }
        let changed = mode != pixel.kind
        text.text = message
        pixel.isHidden = mode == nil
        pixel.kind = mode
        isHidden = message.isEmpty
        if !isHidden && changed && !UIAccessibility.isReduceMotionEnabled {
            let transition = CATransition()
            transition.type = .push
            transition.subtype = .fromTop
            transition.duration = 0.17
            text.layer.add(transition, forKey: "status")
        }
    }
}
