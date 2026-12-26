import UIKit
import SwiftTerm

final class HostPage: ListPage {
    let relay: HarnessRelay
    let scope = RelayScope(vendor: "terminal", directory: "", sessionId: "")
    private var connecting = false

    init(_ relay: HarnessRelay) {
        self.relay = relay
        super.init("远程主机", empty: "请先在电脑上添加主机")
        source = { [weak self] in
            guard let self else { return [] }
            let list = try await relay.call(scope, .hosts).rows("hosts")
            return [Section("由电脑连接", list.map { host in
                Item(host.text("alias"), host.text("status") == "connected" ? "已连接" : "未连接",
                     symbol: "server.rack") { [weak self] in self?.open(host) }
            })]
        }
    }
    required init?(coder: NSCoder) { nil }

    private func open(_ host: Record) {
        guard !connecting else { return }
        connecting = true
        navigationItem.prompt = "正在连接…"
        performTask { [self] in
            defer { connecting = false; navigationItem.prompt = nil }
            let input: Record = ["hostId": host.text("hostId")]
            _ = try await relay.call(scope, .connect, input)
            let page = ListPage(host.text("alias", "终端"))
            let relay = relay
            let showTerminal: (Record) -> Void = { [weak page] row in
                guard let id = row.text("terminalId").nilIfEmpty else { return }
                let target = RelayScope(vendor: "terminal", directory: "", sessionId: id)
                page?.push(TerminalPage(relay, target, title: row.text("title", host.text("alias"))))
            }
            var creating = false
            let start: (String, Bool, String?) -> Void = { [weak page] launch, persistent, attach in
                guard let page, !creating else { return }
                creating = true
                page.performTask {
                    defer { creating = false }
                    var request = input
                    request["launch"] = launch
                    request["persistence"] = persistent ? "tmux" : "plain"
                    request["cols"] = 80
                    request["rows"] = 26
                    request["attachSession"] = attach
                    let opened = try await relay.call(self.scope, .open, request)
                    page.reload()
                    showTerminal(opened)
                }
            }
            page.source = { [weak page] in
                let snapshot = try await relay.call(self.scope, .terminals, input)
                let active = snapshot.rows("terminals").filter { $0.text("status") != "ended" }
                let detached = snapshot.rows("sessions").filter { row in
                    !active.contains(where: { $0.text("sessionName") == row.text("name") })
                }
                let launchers = [("Shell", "shell"), ("Claude Code", "claudeCode"), ("Codex", "codex"), ("Antigravity", "agy")]
                return [
                    Section("运行中", active.map { row in
                        Item(row.text("title", "终端"), row.text("sessionName", row.text("launch")), symbol: "terminal") { showTerminal(row) }
                    }),
                    Section("可接续的 tmux 会话", detached.map { row in
                        Item(row.text("title", row.text("name")), row.text("command"), symbol: "arrow.triangle.2.circlepath") {
                            start("shell", true, row.text("name"))
                        }
                    }),
                    Section("可续接的远程对话", snapshot.rows("histories").map { row in
                        let label = launchers.first { $0.1 == row.text("adapter") }?.0 ?? "远程会话"
                        return Item(row.text("title", label), label, symbol: "clock.arrow.circlepath") { [weak page] in
                            guard let page, !creating else { return }
                            page.confirm("续接远程会话？", button: "续接") {
                                guard !creating else { return }
                                creating = true
                                page.performTask {
                                    defer { creating = false }
                                    var request = input
                                    request["historyId"] = row.text("id")
                                    let opened = try await relay.call(self.scope, .open, request)
                                    page.reload()
                                    showTerminal(opened)
                                }
                            }
                        }
                    }),
                    Section("新建终端", launchers.map { title, kind in
                        Item(title, symbol: "plus.circle") { [weak page] in
                            page?.choose("终端类型", rows: [Item("普通终端", id: "plain"), Item("持久终端", "tmux", id: "tmux")]) { value in
                                start(kind, value.first == "tmux", nil)
                            }
                        }
                    })
                ]
            }
            push(page)
            reload()
        }
    }
}

/// 终端画面。跟看时只显示，不弹键盘。
private final class Screen: TerminalView, HorizontalInput {
    var checkPaste: ((String) -> Void)?
    var focusChanged: ((Bool) -> Void)?
    var writable = false
    override var canBecomeFirstResponder: Bool { writable }
    override func becomeFirstResponder() -> Bool {
        let done = super.becomeFirstResponder()
        focusChanged?(isFirstResponder)
        return done
    }
    override func resignFirstResponder() -> Bool {
        let done = super.resignFirstResponder()
        focusChanged?(isFirstResponder)
        return done
    }
    override func paste(_ sender: Any?) {
        if let text = UIPasteboard.general.string { checkPaste?(text) }
    }
    var grid: (cols: Int, rows: Int) { (terminalDimensions.cols, terminalDimensions.rows) }
    /// 一个字符格的宽高。
    var cell: CGSize {
        let size = getOptimalFrameSize().size, grid = grid
        return CGSize(width: size.width / CGFloat(max(1, grid.cols)), height: size.height / CGFloat(max(1, grid.rows)))
    }
}

/// 手机键盘没有的键，常驻在终端下方，收起键盘也能用。
private final class KeyBar: UIView {
    static let height: CGFloat = 46
    /// 按下 ctrl 后换上的字母：拼音键盘会把组合键的字母收进候选，直接在这里点。
    private static let letters = "cdorbtluwaekzjgsvxpn"
    private unowned let screen: Screen
    private let scroll = UIScrollView()
    private let row = UIStackView()
    private let fade = CAGradientLayer()
    private var control: UIButton!
    private var keyboard: UIButton!
    private var common: [UIButton] = []
    private var combos: [UIButton] = []
    private var repeating: Task<Void, Never>?
    private var repeated = false

    init(_ screen: Screen) {
        self.screen = screen
        super.init(frame: .zero)
        backgroundColor = UIColor(red: 0x18 / 255, green: 0x1A / 255, blue: 0x1F / 255, alpha: 1)
        clipsToBounds = true
        let shelf = UIView()
        fade.startPoint = CGPoint(x: 0, y: 0.5)
        fade.endPoint = CGPoint(x: 1, y: 0.5)
        fade.colors = [UIColor.black.cgColor, UIColor.black.cgColor, UIColor.clear.cgColor]
        shelf.layer.mask = fade
        scroll.showsHorizontalScrollIndicator = false
        scroll.contentInset.right = 16
        row.spacing = 2
        keyboard = key(symbol: "keyboard", label: "键盘") { [weak screen] in
            guard let screen else { return }
            _ = screen.isFirstResponder ? screen.resignFirstResponder() : screen.becomeFirstResponder()
        }
        for (item, parent) in [(shelf, self), (keyboard!, self), (scroll, shelf), (row, scroll)] as [(UIView, UIView)] {
            item.translatesAutoresizingMaskIntoConstraints = false
            parent.addSubview(item)
        }
        let safe = safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            shelf.leadingAnchor.constraint(equalTo: safe.leadingAnchor, constant: 4), shelf.topAnchor.constraint(equalTo: topAnchor),
            shelf.heightAnchor.constraint(equalToConstant: Self.height), shelf.trailingAnchor.constraint(equalTo: keyboard.leadingAnchor),
            keyboard.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -4), keyboard.centerYAnchor.constraint(equalTo: shelf.centerYAnchor),
            scroll.leadingAnchor.constraint(equalTo: shelf.leadingAnchor), scroll.trailingAnchor.constraint(equalTo: shelf.trailingAnchor),
            scroll.topAnchor.constraint(equalTo: shelf.topAnchor), scroll.bottomAnchor.constraint(equalTo: shelf.bottomAnchor),
            row.leadingAnchor.constraint(equalTo: scroll.contentLayoutGuide.leadingAnchor), row.trailingAnchor.constraint(equalTo: scroll.contentLayoutGuide.trailingAnchor),
            row.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor), row.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor),
            row.centerYAnchor.constraint(equalTo: scroll.frameLayoutGuide.centerYAnchor)
        ])
        control = add("ctrl", label: "Control") { $0.controlModifier.toggle() }
        // 常用的排在前面，不用横滑就能按到
        common = [
            add("esc", label: "Esc") { $0.send([0x1B]) },
            add("⇧tab", label: "Shift Tab") { $0.send([0x1B, 0x5B, 0x5A]) },
            add(symbol: "arrow.up", label: "上", hold: true) { $0.sendKeyUp() },
            add(symbol: "arrow.down", label: "下", hold: true) { $0.sendKeyDown() },
            add(symbol: "return", label: "回车") { $0.send([0x0D]) },
            control,
            add("tab", label: "Tab") { $0.send([0x09]) },
            add(symbol: "arrow.left", label: "左", hold: true) { $0.sendKeyLeft() },
            add(symbol: "arrow.right", label: "右", hold: true) { $0.sendKeyRight() },
            add("/", label: "斜杠") { $0.send(txt: "/") },
            add("^C", label: "Control C") { $0.send([0x03]) },
            add(symbol: "doc.on.clipboard", label: "粘贴") { $0.paste(nil) }
        ]
        combos = [control] + Self.letters.map { letter in
            add(String(letter), label: "Control \(letter.uppercased())") { screen in
                screen.controlModifier = false
                screen.send([(letter.asciiValue ?? 0) & 0x1F])
            }
        }
        common.forEach(row.addArrangedSubview)
        NotificationCenter.default.addObserver(self, selector: #selector(refresh), name: .terminalViewControlModifierReset, object: nil)
    }
    required init?(coder: NSCoder) { nil }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard let shelf = scroll.superview, shelf.bounds.width > 0 else { return }
        fade.frame = shelf.bounds
        fade.locations = [0, NSNumber(value: 1 - 20 / shelf.bounds.width), 1]
    }

    @objc func refresh() {
        let combined = screen.controlModifier
        if control.isSelected != combined {
            control.isSelected = combined
            row.arrangedSubviews.forEach { $0.removeFromSuperview() }
            (combined ? combos : common).forEach(row.addArrangedSubview)
            scroll.contentOffset = .zero
        }
        keyboard.configuration?.image = icon(screen.isFirstResponder ? "keyboard.chevron.compact.down" : "keyboard")
        keyboard.accessibilityLabel = screen.isFirstResponder ? "收起键盘" : "键盘"
    }

    private func add(_ title: String = "", symbol: String? = nil, label: String, hold: Bool = false,
                     _ press: @escaping (Screen) -> Void) -> UIButton {
        key(title, symbol: symbol, label: label, hold: hold) { [weak self] in
            guard let self else { return }
            press(screen)
            refresh()
        }
    }

    /// `hold` 为真时长按连发。
    private func key(_ title: String = "", symbol: String? = nil, label: String, hold: Bool = false, _ press: @escaping () -> Void) -> UIButton {
        var config = UIButton.Configuration.plain()
        config.title = title.nilIfEmpty
        config.titleLineBreakMode = .byClipping
        config.image = symbol.flatMap(icon)
        config.preferredSymbolConfigurationForImage = .init(pointSize: 15, weight: .medium)
        config.contentInsets = .init(top: 0, leading: 10, bottom: 0, trailing: 10)
        config.background.cornerRadius = 9
        config.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { input in
            var output = input
            output.font = .monospacedSystemFont(ofSize: 15, weight: .medium)
            return output
        }
        let button = UIButton(configuration: config)
        button.configurationUpdateHandler = { button in
            button.configuration?.baseForegroundColor = button.isSelected ? .onBrandContainer : .label
            button.configuration?.background.backgroundColor = button.isSelected ? .brandContainer : button.isHighlighted ? .systemFill : .clear
        }
        button.accessibilityLabel = label
        button.heightAnchor.constraint(equalToConstant: 36).isActive = true
        button.widthAnchor.constraint(greaterThanOrEqualToConstant: 44).isActive = true
        if hold {
            button.addAction(UIAction { [weak self] _ in
                self?.repeated = false
                self?.repeating?.cancel()
                self?.repeating = Task { [weak self] in
                    try? await Task.sleep(for: .milliseconds(380))
                    while !Task.isCancelled {
                        self?.repeated = true
                        press()
                        try? await Task.sleep(for: .milliseconds(70))
                    }
                }
            }, for: .touchDown)
            button.addAction(UIAction { [weak self] _ in self?.repeating?.cancel() }, for: [.touchUpInside, .touchUpOutside, .touchCancel])
        }
        button.addAction(touchAction(.selection) { [weak self] _ in
            if hold, self?.repeated == true { return }
            press()
        }, for: .touchUpInside)
        return button
    }
}

/// 远程终端。控制中按手机屏宽重排；跟看时照电脑的行列画出，整幅缩到屏宽，可放大查看。
final class TerminalPage: UIViewController, TerminalViewDelegate, UIScrollViewDelegate, UIGestureRecognizerDelegate {
    private static let ground = UIColor(red: 0x0D / 255, green: 0x0E / 255, blue: 0x11 / 255, alpha: 1)
    /// 与桌面终端深色下的 16 色一致。
    private static let palette = [
        0x2E3436, 0xCC0000, 0x4E9A06, 0xC4A000, 0x3465A4, 0x75507B, 0x06989A, 0xD3D7CF,
        0x555753, 0xEF2929, 0x8AE234, 0xFCE94F, 0x729FCF, 0xAD7FA8, 0x34E2E2, 0xEEEEEC
    ].map { (hex: UInt32) in SwiftTerm.Color(red8: UInt16(hex >> 16 & 0xFF), green8: UInt16(hex >> 8 & 0xFF), blue8: UInt16(hex & 0xFF)) }
    private static let sizeKey = "terminalTextSize"
    /// 跟看时字号的上限。
    private static let watchSize = 12.0
    private static let watchZoom: CGFloat = 1.5

    let control: SessionControl
    /// 跟看时缩放与平移的画布；`stage` 承担缩放，终端自己的尺寸不受影响。
    private let canvas = UIScrollView()
    private let stage = UIView()
    fileprivate let screen = Screen(frame: CGRect(x: 0, y: 0, width: 360, height: 520),
                                    font: .monospacedSystemFont(ofSize: watchSize, weight: .regular))
    private lazy var keys = KeyBar(screen)
    private var canvasBottom: NSLayoutConstraint!
    private var viewTask: Task<Void, Never>?
    private var writing: Task<Void, Never>?
    private var resizing: Task<Void, Never>?
    private var pending = Data()
    private var inputSeq = 0
    private var frameSeq: Int?
    /// 远端当前的行列。
    private var remote: (cols: Int, rows: Int)?
    private var fitted: CGFloat = 0
    private var textSize = UserDefaults.standard.object(forKey: sizeKey) as? Double ?? 11
    private var pinchFrom = 0.0
    private var button: UIBarButtonItem!
    private var active = false
    /// 点开终端就是要操作它：第一次打开直接接管。断线或切回前台后只跟看，由用户再点接管。
    private var opening = true

    init(_ relay: HarnessRelay, _ scope: RelayScope, title: String) {
        control = SessionControl(relay, scope)
        super.init(nibName: nil, bundle: nil)
        self.title = title
        hidesBottomBarWhenPushed = true
    }
    required init?(coder: NSCoder) { nil }
    deinit { viewTask?.cancel(); writing?.cancel(); resizing?.cancel() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = Self.ground
        view.overrideUserInterfaceStyle = .dark
        screen.nativeBackgroundColor = Self.ground
        screen.nativeForegroundColor = UIColor(red: 0xE7 / 255, green: 0xE9 / 255, blue: 0xEE / 255, alpha: 1)
        screen.caretColor = screen.nativeForegroundColor
        screen.installColors(Self.palette)
        screen.inputAccessoryView = nil
        screen.terminalDelegate = self
        screen.isUserInteractionEnabled = false
        screen.checkPaste = { [weak self] text in self?.paste(text) }
        screen.focusChanged = { [weak self] _ in self?.keys.refresh() }
        canvas.delegate = self
        canvas.contentInsetAdjustmentBehavior = .never
        canvas.showsVerticalScrollIndicator = false
        canvas.showsHorizontalScrollIndicator = false
        canvas.isHidden = true
        stage.addSubview(screen)
        canvas.addSubview(stage)
        for item in [canvas, keys] {
            item.translatesAutoresizingMaskIntoConstraints = false
            view.addSubview(item)
        }
        let safe = view.safeAreaLayoutGuide
        canvasBottom = canvas.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor)
        NSLayoutConstraint.activate([
            canvas.topAnchor.constraint(equalTo: safe.topAnchor), canvasBottom,
            canvas.leadingAnchor.constraint(equalTo: safe.leadingAnchor, constant: 6), canvas.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -6),
            // 底色铺到屏幕底边，键盘的圆角后面不露黑块
            keys.topAnchor.constraint(equalTo: canvas.bottomAnchor), keys.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            keys.leadingAnchor.constraint(equalTo: view.leadingAnchor), keys.trailingAnchor.constraint(equalTo: view.trailingAnchor)
        ])
        let focus = UITapGestureRecognizer(target: self, action: #selector(focus))
        focus.cancelsTouchesInView = false
        focus.delegate = self
        screen.addGestureRecognizer(focus)
        let pinch = UIPinchGestureRecognizer(target: self, action: #selector(pinch))
        pinch.delegate = self
        screen.addGestureRecognizer(pinch)
        let magnify = UITapGestureRecognizer(target: self, action: #selector(magnify))
        magnify.numberOfTapsRequired = 2
        canvas.addGestureRecognizer(magnify)

        button = UIBarButtonItem(title: "接管", primaryAction: UIAction { [weak self] _ in
            guard let self else { return }
            control.toggle(from: self)
        })
        button.isEnabled = false
        let more = UIBarButtonItem(image: icon("ellipsis.circle"),
                                   menu: UIMenu(children: [UIDeferredMenuElement.uncached { [weak self] done in done(self?.actions() ?? []) }]))
        more.accessibilityLabel = "更多"
        navigationItem.rightBarButtonItems = [more, button]
        control.changed = { [weak self] active, reason in self?.controlChanged(active, reason) }
        showKeys()
        contentUnavailableConfiguration = UIContentUnavailableConfiguration.loading()
        NotificationCenter.default.addObserver(self, selector: #selector(reconnect), name: UIApplication.willEnterForegroundNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(stop), name: UIApplication.didEnterBackgroundNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(keyboardMoved), name: UIResponder.keyboardWillChangeFrameNotification, object: nil)
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        tabContainer?.setTerminalVisible(true)
        // 终端固定深底，浅色模式下标题和状态也要用浅色字。
        navigationController?.navigationBar.overrideUserInterfaceStyle = .dark
    }
    private var tabContainer: RootTabs? {
        var next = parent
        while let page = next {
            if let root = page as? RootTabs { return root }
            next = page.parent
        }
        return nil
    }
    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        tabContainer?.setTerminalVisible(false)
        navigationController?.navigationBar.overrideUserInterfaceStyle = .unspecified
        navigationController?.setNavigationBarHidden(false, animated: animated)
    }
    override func viewDidAppear(_ animated: Bool) { super.viewDidAppear(animated); active = true; reconnect() }
    override func viewDidDisappear(_ animated: Bool) { super.viewDidDisappear(animated); active = false; stop() }
    override func viewDidLayoutSubviews() { super.viewDidLayoutSubviews(); arrange() }

    // MARK: 版面

    /// 横屏打字时键盘占去一半，标题栏也让出来，否则终端只剩几行。
    @objc private func keyboardMoved(_ note: Notification) {
        guard active, let window = view.window, let frame = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect else { return }
        let covered = window.bounds.intersection(window.convert(frame, from: nil)).height
        let tight = control.active && window.bounds.width > window.bounds.height && covered > window.bounds.height / 3
        navigationController?.setNavigationBarHidden(tight && traitCollection.verticalSizeClass == .compact, animated: true)
    }

    private func controlChanged(_ active: Bool, _ reason: String) {
        pending.removeAll()
        writing?.cancel()
        writing = nil
        resizing?.cancel()
        inputSeq = 0
        show(reason.nilIfEmpty ?? (active ? "此设备控制中" : "跟看中"))
        button.title = active ? "交还" : "接管"
        screen.writable = active
        screen.isUserInteractionEnabled = active
        if !active {
            screen.controlModifier = false
            _ = screen.resignFirstResponder()
        }
        showKeys()
        view.layoutIfNeeded()
        arrange()
        if active { syncSize() }
    }

    private func showKeys() {
        keys.isHidden = !control.active
        canvasBottom.constant = control.active ? -KeyBar.height : 0
        keys.refresh()
    }

    private func arrange() {
        let room = canvas.bounds.size
        guard room.width > 0, room.height > 0 else { return }
        // 换字号时终端按当时的外框重算行列，中途变少会截掉内容：跟看的字不比控制时大，所以交还先换字，接管先换外框。
        var size = room
        if !control.active {
            guard let remote else { return }
            setFont(min(textSize, Self.watchSize))
            let cell = screen.cell
            // 多留半点，取整时才不会少一行一列
            size = CGSize(width: cell.width * CGFloat(remote.cols) + 0.5, height: cell.height * CGFloat(remote.rows) + 0.5)
        }
        let redo = stage.bounds.size != size || fitted != room.width
        if redo {
            fitted = room.width
            canvas.minimumZoomScale = 1
            canvas.maximumZoomScale = 1
            canvas.zoomScale = 1
            stage.frame = CGRect(origin: .zero, size: size)
            screen.frame = stage.bounds
            screen.layoutIfNeeded()
            canvas.contentSize = size
        }
        if control.active { setFont(textSize) }
        canvas.isScrollEnabled = !control.active
        let whole = wholeScale
        canvas.minimumZoomScale = min(whole, room.height / size.height)
        canvas.maximumZoomScale = control.active ? 1 : Self.watchZoom
        if redo { canvas.zoomScale = whole }
        center()
        // 命令行在最下面
        if redo { canvas.contentOffset = CGPoint(x: -canvas.contentInset.left, y: max(-canvas.contentInset.top, canvas.contentSize.height - room.height)) }
    }

    private func setFont(_ size: Double) {
        if screen.font.pointSize != size { screen.font = .monospacedSystemFont(ofSize: size, weight: .regular) }
    }

    /// 整幅画面正好占满屏宽时的比例。
    private var wholeScale: CGFloat { min(Self.watchZoom, canvas.bounds.width / max(1, stage.bounds.width)) }

    private func center() {
        let room = canvas.bounds.size, size = canvas.contentSize
        canvas.contentInset = UIEdgeInsets(top: max(0, (room.height - size.height) / 2), left: max(0, (room.width - size.width) / 2), bottom: 0, right: 0)
    }

    func viewForZooming(in scrollView: UIScrollView) -> UIView? { stage }
    func scrollViewDidZoom(_ scrollView: UIScrollView) { center() }

    @objc private func magnify(_ tap: UITapGestureRecognizer) {
        guard !control.active else { return }
        if canvas.zoomScale > wholeScale + 0.01 { canvas.setZoomScale(wholeScale, animated: true); return }
        let near = min(Self.watchZoom, max(1, wholeScale * 1.8))
        guard near > canvas.zoomScale + 0.01 else { return }
        let point = tap.location(in: stage), room = CGSize(width: canvas.bounds.width / near, height: canvas.bounds.height / near)
        canvas.zoom(to: CGRect(x: point.x - room.width / 2, y: point.y - room.height / 2, width: room.width, height: room.height), animated: true)
    }

    /// 终端程序开着鼠标上报时，SwiftTerm 只转发点击、不弹键盘，这里补上。
    @objc private func focus() {
        if control.active, !screen.isFirstResponder { _ = screen.becomeFirstResponder() }
    }

    @objc private func pinch(_ gesture: UIPinchGestureRecognizer) {
        if gesture.state == .began { pinchFrom = textSize }
        if gesture.state == .changed { setText(pinchFrom * gesture.scale) }
    }

    private func setText(_ size: Double) {
        let next = min(20, max(7, size.rounded()))
        guard control.active, next != textSize else { return }
        textSize = next
        UserDefaults.standard.set(next, forKey: Self.sizeKey)
        TouchFeedback.play(.selection)
        arrange()
    }

    func gestureRecognizer(_ gesture: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool { true }

    private func actions() -> [UIMenuElement] {
        let log = touchAction(title: "会话记录", image: icon("text.book.closed")) { [weak self] _ in self?.history() }
        guard control.active else { return [log] }
        let size = UIMenu(options: .displayInline, children: [
            touchAction(title: "缩小文字", image: icon("textformat.size.smaller"), attributes: .keepsMenuPresented) { [weak self] _ in
                self.map { $0.setText($0.textSize - 1) }
            },
            touchAction(title: "放大文字", image: icon("textformat.size.larger"), attributes: .keepsMenuPresented) { [weak self] _ in
                self.map { $0.setText($0.textSize + 1) }
            }
        ])
        size.preferredElementSize = .medium
        return [log, size]
    }

    private func show(_ text: String) { navigationItem.subtitle = text }

    /// 还没有画面时原因放在正中，否则留着最后的画面。
    private func fail(_ text: String) {
        show(text)
        guard canvas.isHidden else { return }
        var empty = UIContentUnavailableConfiguration.empty()
        empty.image = icon("terminal")
        empty.text = text
        contentUnavailableConfiguration = empty
    }

    // MARK: 画面

    @objc private func stop() {
        viewTask?.cancel()
        viewTask = nil
        frameSeq = nil
        control.release()
    }
    @objc private func reconnect() {
        guard active else { return }
        stop()
        button.isEnabled = false
        show("正在连接…")
        let take = opening
        opening = false
        viewTask = Task { [weak self, control] in
            var refused: String?
            if take {
                do {
                    try await control.ensure()
                    // 先换成手机的行列再取画面，打开时不闪一下电脑的版面。
                    await self?.resizing?.value
                } catch is CancellationError {
                    if Task.isCancelled { return }
                } catch { refused = error.localizedDescription }
            }
            while self != nil && !Task.isCancelled {
                do {
                    try await control.relay.watch(control.scope) { [weak self] event in
                        guard let self else { throw CancellationError() }
                        let seq = event.number("seq")
                        let kind = event.text("type")
                        var data = Data()
                        if kind == "term.snapshot" || kind == "term.output" {
                            guard let encoded = event["data"] as? String, let bytes = Data(base64Encoded: encoded),
                                  event["seq"] is NSNumber, seq >= 0 else { throw ServiceError("无法解码终端画面") }
                            data = bytes
                        }
                        switch kind {
                        case "term.snapshot":
                            let size = (cols: event.number("cols"), rows: event.number("rows"))
                            if size.cols > 0, size.rows > 0 { remote = size }
                            if canvas.isHidden { canvas.isHidden = false; contentUnavailableConfiguration = nil }
                            if !control.active { arrange() } else if size != screen.grid { syncSize() }
                            // 没有漏掉输出的快照只为换行列而来，回滚留着。
                            let intact = seq == frameSeq
                            if !intact { screen.resetToInitialState() }
                            frameSeq = seq
                            show(control.active ? "此设备控制中" : refused ?? "跟看中")
                            button.isEnabled = true
                            // 跟看普通画面时内容已经齐了，由终端自己重排：电脑的网格变窄时会截断长行，不能拿来重画。
                            // 控制时手机先换、电脑后换，其间的输出可能排错，照样重画可见屏。
                            if intact, !control.active, screen.terminalInputStateSnapshot()?.isAlternateBuffer == false { return }
                        case "term.output":
                            // seq 是输出末尾的累计字节位置，终端块可能包含多字节文字和控制序列。
                            guard let latest = frameSeq else { throw ServiceError("正在等待终端快照") }
                            if seq <= latest { return }
                            guard seq - latest == data.count else { throw ServiceError("画面需要重新同步") }
                            frameSeq = seq
                        case "term.removed": throw ServiceError("此终端已关闭", status: 404)
                        case "state":
                            if event.text("status") == "ended" { throw ServiceError("此终端已结束", status: 404) }
                            return
                        default: return
                        }
                        if !data.isEmpty { screen.feed(byteArray: Array(data)[...]) }
                    }
                } catch is CancellationError { return }
                catch let error as ServiceError where [401,403,404,409].contains(error.status) {
                    self?.control.release()
                    self?.button.isEnabled = false
                    self?.fail(error.localizedDescription)
                    return
                } catch {
                    self?.show(error.localizedDescription)
                }
                refused = nil
                self?.control.release()
                self?.button.isEnabled = false
                self?.frameSeq = nil
                self?.show("正在重连…")
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    private func history() {
        performTask { [self] in
            let result: Record
            do { result = try await control.relay.call(control.scope, .conversation) }
            catch let error as ServiceError where [400, 404, 409].contains(error.status) { result = [:] }
            let entries = result.rows("entries").compactMap { item -> String? in
                let text = item.text("text", item.text("name"))
                if text.isEmpty { return nil }
                let kind = ["user": "我", "text": "回复", "thinking": "思考", "toolUse": "工具", "toolResult": "结果"][item.text("kind")] ?? ""
                return kind + "\n" + text
            }
            if !entries.isEmpty { sheet(TextPage("会话记录", text: entries.joined(separator: "\n\n"))); return }
            let data = try await control.relay.call(control.scope, .history)
            guard let bytes = Data(base64Encoded: data.text("data")), !bytes.isEmpty else { throw ServiceError("此终端没有可读的历史记录") }
            sheet(TextPage("终端记录", text: String(decoding: bytes, as: UTF8.self), code: true))
        }
    }

    private func paste(_ text: String) {
        guard control.active, let epoch = control.epoch else { return }
        guard text.utf8.count < 256 * 1024 else { showError(ServiceError("请分段粘贴")); return }
        if text.contains(where: { $0.isNewline }) || text.unicodeScalars.contains(where: { $0.value < 32 }) {
            confirm("粘贴到远端终端？", String(text.prefix(1000)), button: "粘贴") { [weak self] in
                if self?.control.epoch == epoch { self?.screen.pasteText(text) }
            }
        } else { screen.pasteText(text) }
    }

    func sizeChanged(source: TerminalView, newCols: Int, newRows: Int) { syncSize() }

    /// 控制中让远端按手机的行列排版；交还后由电脑恢复原来的尺寸。
    private func syncSize() {
        guard let id = control.epoch else { return }
        resizing?.cancel()
        resizing = performTask(feedbackOnError: false) { [weak self, control] in
            try await Task.sleep(for: .milliseconds(120))
            guard let size = self?.screen.grid, (2...1000).contains(size.cols), (2...500).contains(size.rows) else { return }
            try await control.send(.resize, HarnessTerminalSize(cols: size.cols, rows: size.rows).fields(), expected: id)
            self?.remote = size
        }
    }

    func send(source: TerminalView, data: ArraySlice<UInt8>) {
        guard let epoch = control.epoch, !data.isEmpty else { return }
        if pending.count + data.count > 512 * 1024 { control.release("输入积压，已暂停控制"); return }
        pending.append(contentsOf: data)
        guard writing == nil else { return }
        writing = Task { [weak self, control] in
            defer { if control.epoch == epoch { self?.writing = nil } }
            do {
                while !Task.isCancelled && control.epoch == epoch {
                    try await Task.sleep(for: .milliseconds(24))
                    guard let self, !pending.isEmpty else { return }
                    let packet = pending
                    pending.removeAll(keepingCapacity: true)
                    inputSeq += 1
                    let utf8 = String(data: packet, encoding: .utf8)
                    let value = utf8 ?? String(packet.map { Character(UnicodeScalar($0)) })
                    let input = HarnessTerminalInput(inputSeq: inputSeq, origin: "key", encoding: utf8 == nil ? "binary" : "utf8", data: value)
                    let ack = try await control.send(.input, input.fields(), expected: epoch)
                    guard ack.number("applied") == inputSeq else { throw ServiceError("终端输入序号不一致") }
                    if ack.flag("reclaimed") { show("已从 Agent 收回，首个按键未转发") }
                    if pending.isEmpty { return }
                }
            } catch is CancellationError {
            } catch {
                if control.epoch == epoch { control.release("输入未确认，请重新接管") }
                self?.showError(error)
            }
        }
    }

    func setTerminalTitle(source: TerminalView, title: String) {}
    func hostCurrentDirectoryUpdate(source: TerminalView, directory: String?) {}
    func scrolled(source: TerminalView, position: Double) {}
    func clipboardCopy(source: TerminalView, content: Data) {}
    func clipboardRead(source: TerminalView) -> Data? { nil }
    func iTermContent(source: TerminalView, content: ArraySlice<UInt8>) {}
    func rangeChanged(source: TerminalView, startY: Int, endY: Int) {}
    func bell(source: TerminalView) {}
    func requestOpenLink(source: TerminalView, request: TerminalLinkRequest) {
        guard let url = URL(string: request.link), ["http", "https"].contains(url.scheme?.lowercased() ?? "") else { return }
        confirm("打开链接？", url.absoluteString, button: "打开") { UIApplication.shared.open(url) }
    }
    func requestOpenLink(source: TerminalView, link: String, params: [String: String]) {}
}
