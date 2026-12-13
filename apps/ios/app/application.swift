import UIKit

@main
final class CodaApp: UIResponder, UIApplicationDelegate {
    func application(_ application: UIApplication, configurationForConnecting session: UISceneSession,
                     options: UIScene.ConnectionOptions) -> UISceneConfiguration {
        let config = UISceneConfiguration(name: "Coda", sessionRole: session.role)
        config.delegateClass = SceneDelegate.self
        return config
    }
}

final class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?
    private(set) var feedback: TouchFeedback?
    private var revision: Int64 = 0

    func scene(_ scene: UIScene, willConnectTo session: UISceneSession, options: UIScene.ConnectionOptions) {
        guard let scene = scene as? UIWindowScene else { return }
        let window = UIWindow(windowScene: scene)
        self.window = window
        feedback = TouchFeedback(window: window)
        window.tintColor = .label
        window.rootViewController = StartupPage()
        window.makeKeyAndVisible()
    }

    private func active(_ value: Bool) {
        revision += 1
        codaIosLifecycle(revision, value)
    }
    func sceneDidBecomeActive(_ scene: UIScene) { active(true) }
    func sceneDidEnterBackground(_ scene: UIScene) { active(false) }
}

private final class StartupPage: UIViewController {
    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        start()
    }

    private func start() {
        contentUnavailableConfiguration = UIContentUnavailableConfiguration.loading()
        Task { [self] in
            do {
                try await Native.start()
                guard let window = view.window else { return }
                window.rootViewController = RootTabs()
            } catch {
                var failed = UIContentUnavailableConfiguration.empty()
                failed.text = "无法打开 Coda"
                failed.secondaryText = error.localizedDescription
                failed.button.title = "重试"
                failed.buttonProperties.primaryAction = touchAction { [weak self] _ in self?.start() }
                contentUnavailableConfiguration = failed
            }
        }
    }
}

final class RootTabs: UIViewController, UISplitViewControllerDelegate {
    private let dock = ModuleDock()
    private lazy var sidebar = SessionSidebar(self)
    private(set) weak var sessionOwner: BotPage?
    private var selectedIndex = 0 { didSet { display() } }
    private var active: UIViewController?
    private var terminalVisible = false
    private var keyboardVisible = false
    private(set) var computer: Record = [:]
    var remote: API? { computer.text("deviceId").nilIfEmpty.map { API(device: $0) } }
    private var pages: [UINavigationController] = []
    private var columns: [UISplitViewController] = []
    private var botPage: BotPage!
    fileprivate private(set) var computerBot: BotPage?
    let continuity = BotContinuity()
    private var connectionRefresh: Task<Void, Never>?
    private var openingModule: Task<Void, Never>?
    private var handoff: Task<Void, Never>?

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        botPage = BotPage(root: self, api: API())
        sessionOwner = botPage
        pages = ClientProduct.allCases.map { product in
            PageNavigation(rootViewController: product == .bot ? botPage : UIViewController())
        }
        if UIDevice.current.userInterfaceIdiom == .pad {
            columns = pages.enumerated().map { i, nav in
                let split = UISplitViewController(style: .doubleColumn)
                split.delegate = self
                split.preferredDisplayMode = .oneBesideSecondary
                split.preferredSplitBehavior = .tile
                split.minimumPrimaryColumnWidth = 248
                split.maximumPrimaryColumnWidth = 345
                split.preferredPrimaryColumnWidthFraction = 0.32
                if i == 0 {
                    split.displayModeButtonVisibility = .never
                    split.setViewController(sessionColumn(botPage), for: .primary)
                    split.setViewController(nav, for: .secondary)
                } else {
                    split.setViewController(nav, for: .primary)
                }
                return split
            }
        }
        dock.frame = view.bounds
        dock.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        dock.presenter = self
        dock.select = { [weak self] product in self?.chooseModule(product) }
        view.addSubview(dock)
        sidebar.attach(to: view)
        display()
        NotificationCenter.default.addObserver(self, selector: #selector(keyboardChanged),
                                               name: UIResponder.keyboardWillChangeFrameNotification, object: nil)
        continuity.changed = { [weak self] merged, all in
            self?.botPage.syncChanged(merged, refreshAll: all)
            self?.computerBot?.syncChanged(merged, refreshAll: all)
        }
        refreshConnection()
        NotificationCenter.default.addObserver(self, selector: #selector(pauseSync), name: UIApplication.didEnterBackgroundNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(refreshConnection),
                                               name: UIApplication.didBecomeActiveNotification, object: nil)
    }

    func splitViewController(_ split: UISplitViewController,
                             topColumnForCollapsingToProposedTopColumn proposed: UISplitViewController.Column) -> UISplitViewController.Column {
        if split === columns.first { return .secondary }
        return split.viewController(for: .secondary) == nil ? .primary : proposed
    }

    /// 只给当前模块的一级导航区域挂接侧栏。分栏详情、模态页和返回转场交给 UIKit。
    var sessionEntryView: UIView? {
        guard pages.indices.contains(selectedIndex), presentedViewController == nil,
              transitionCoordinator == nil, active?.transitionCoordinator == nil else { return nil }
        let navigation = pages[selectedIndex]
        guard navigation.viewControllers.count == 1, navigation.transitionCoordinator == nil,
              navigation.presentedViewController == nil, let view = navigation.viewIfLoaded,
              view.window != nil else { return nil }
        return view
    }

    func openSessions() { sidebar.open() }

    private func sessionColumn(_ page: BotPage) -> UINavigationController {
        let panel = page.sessionPanel(column: true)
        panel.perform = { [weak self, weak page] destination in
            if let page { self?.routeSession(destination, from: page) }
        }
        let navigation = UINavigationController(rootViewController: panel)
        navigation.setNavigationBarHidden(true, animated: false)
        return navigation
    }

    func routeSession(_ destination: SessionDestination, from page: BotPage) {
        guard sessionOwner === page, presentedViewController == nil else { return }
        if case .settings = destination { sheet(SettingsPage(self)); return }
        chooseModule(.bot)
        columns.first?.show(.secondary)
        page.openSession(destination)
    }

    private func showBot(_ page: BotPage) {
        if sessionOwner !== page { sidebar.sourceChanged() }
        sessionOwner = page
        pages[0].setViewControllers([page], animated: false)
        if let split = columns.first {
            split.setViewController(sessionColumn(page), for: .primary)
            split.show(.secondary)
        }
        page.updateLocation()
    }

    @objc private func pauseSync() {
        handoff?.cancel()
        connectionRefresh?.cancel()
        continuity.stop()
    }

    func bindBot(from page: UIViewController) {
        guard let api = remote else {
            selectComputer(from: page) { [weak self, weak page] in
                guard let self, let page else { return }
                bindBot(from: page)
            }
            return
        }
        continuity.request(api, from: page, host: computer.text("name", "电脑"))
    }

    func pauseReconnect() {
        connectionRefresh?.cancel()
        connectionRefresh = nil
    }

    @objc fileprivate func refreshConnection() {
        pauseReconnect()
        connectionRefresh = Task { [weak self] in
            let api = API()
            while !Task.isCancelled {
                guard let status = try? await api.json(.connectionConnection), !Task.isCancelled else { return }
                guard let primary = status.text("botPrimaryDevice").nilIfEmpty,
                      status.text("mode") == "local", !status.flag("manualDisconnect") else {
                    self?.applyConnection(status)
                    return
                }
                self?.applyConnection(status)
                do {
                    try await self?.connectPrimary(primary, using: api)
                    return
                } catch {
                    guard !Task.isCancelled else { return }
                    // 电脑未上线时不打断本机对话，下一轮先重新读取同账号绑定和手动断开状态。
                    try? await Task.sleep(for: .seconds(45))
                    guard UIApplication.shared.applicationState == .active else { return }
                }
            }
        }
    }

    private func connectPrimary(_ primary: String, using api: API) async throws {
        try api.validate()
        guard continuity.primaryDevice == primary, remote == nil else { throw CancellationError() }
        _ = try await api.json(.connectionConnect, ["deviceId": primary])
        let state = try await api.json(.connectionConnection)
        try api.validate()
        guard state.text("deviceId") == primary, state.text("kind") == "relay",
              state.text("botPrimaryDevice") == primary else { throw ServiceError("主工作机已变化，请重新选择") }
        applyConnection(state)
    }

    func resumePrimary(from page: UIViewController) {
        guard let primary = continuity.primaryDevice else { return }
        if remote?.device == primary {
            continuity.refresh()
        } else if remote != nil {
            selectComputer(from: page) {}
        } else {
            pauseReconnect()
            connectionRefresh = page.performTask { [weak self] in
                guard let self else { return }
                let api = API()
                let current = try await api.json(.connectionConnection)
                guard current.text("botPrimaryDevice") == primary, current.text("mode") == "local" else {
                    applyConnection(current)
                    return
                }
                do { try await connectPrimary(primary, using: api) }
                catch {
                    if !Task.isCancelled { refreshConnection() }
                    throw error
                }
            }
        }
    }

    private func applyConnection(_ status: Record) {
        let value = status.text("kind") == "relay" ? status : [:]
        if value.text("deviceId") != computer.text("deviceId") {
            switchComputer(status, fromRefresh: true)
        } else {
            computer = value
            computerBot?.updateLocation()
            continuity.connect(remote, status: status)
        }
    }

    private func display() {
        let next: UIViewController = columns.isEmpty ? pages[selectedIndex] : columns[selectedIndex]
        dock.selected = ClientProduct.allCases[selectedIndex]
        if active === next { return }
        if let old = active {
            old.willMove(toParent: nil)
            old.view.removeFromSuperview()
            old.removeFromParent()
        }
        active = next
        addChild(next)
        setTerminalVisible(false)
        next.view.frame = view.bounds
        next.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.insertSubview(next.view, belowSubview: dock)
        next.didMove(toParent: self)
        setNeedsStatusBarAppearanceUpdate()
    }

    override var childForStatusBarStyle: UIViewController? { active }

    func setTerminalVisible(_ visible: Bool) {
        terminalVisible = visible
        active?.additionalSafeAreaInsets.bottom = visible ? 0 : ModuleDock.height
        dock.isHidden = visible || keyboardVisible
    }

    @objc private func keyboardChanged(_ note: Notification) {
        guard let end = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect,
              let window = view.window else { return }
        let rect = view.convert(end, from: window.screen.coordinateSpace)
        keyboardVisible = rect.intersects(view.bounds) && rect.maxY >= view.bounds.maxY - 1 && rect.height > 1
        dock.isHidden = terminalVisible || keyboardVisible
    }

    private func chooseModule(_ product: ClientProduct) {
        handoff?.cancel()
        openingModule?.cancel()
        guard let index = ClientProduct.allCases.firstIndex(of: product) else { return }
        if product == .bot { selectedIndex = index; return }
        guard remote != nil else {
            selectComputer(from: self) { [weak self] in self?.openModule(index) }
            return
        }
        openModule(index)
    }

    private func prepareModule(_ index: Int) {
        guard let api = remote, pages[index].viewControllers.first?.title == nil else { return }
        let page: UIViewController
        switch ClientProduct.allCases[index] {
        case .bot: return
        case .work: page = WorkPage(api)
        case .harness: page = HarnessPage(api)
        case .science: page = SciencePage(api)
        case .news: page = NewsPage(api)
        }
        page.navigationItem.leftBarButtonItem = buttonItem("desktopcomputer", "切换电脑") { [weak self] in
            guard let self else { return }
            selectComputer(from: self) { [weak self] in self?.openModule(index) }
        }
        page.navigationItem.prompt = computer.text("name")
        pages[index].setViewControllers([page], animated: false)
    }

    private func openModule(_ index: Int) {
        guard let api = remote else { return }
        openingModule?.cancel()
        let product = ClientProduct.allCases[index]
        openingModule = performTask { [self] in
            do {
                let host: ClientCapabilities = try await api.typed(.clientCapabilities)
                guard let module = host.modules.first(where: { $0.id == product.rawValue }), module.installed else {
                    throw ServiceError("请先在电脑上安装 \(product.title)")
                }
                if !module.enabled { throw ServiceError("请在电脑的「设置 → 模块」启用 \(product.title)") }
                if product == .harness && !host.nativeRelay { throw ServiceError("电脑不支持可信接力，请更新桌面端") }
            } catch let e as ServiceError where e.status == 404 {
                if product == .harness { throw ServiceError("电脑尚不支持可信接力，请更新桌面端") }
            }
            try api.validate()
            prepareModule(index)
            selectedIndex = index
        }
    }

    func selectComputer(from presenter: UIViewController, completion: @escaping () -> Void) {
        let picker = DevicePage(root: self, completion: completion)
        presenter.sheet(picker)
    }

    func switchComputer(_ device: Record, fromRefresh: Bool = false) {
        handoff?.cancel()
        openingModule?.cancel()
        Native.disconnect()
        computer = device.text("kind") == "relay" ? device : [:]
        continuity.connect(remote, status: device)
        if !fromRefresh { pauseReconnect() }
        if selectedIndex != 0 { selectedIndex = 0 }
        if computerBot != nil {
            showBot(botPage)
            computerBot?.stopWatching()
            computerBot = nil
        }
        for nav in pages.dropFirst() { nav.setViewControllers([UIViewController()], animated: false) }
        for split in columns.dropFirst() { split.setViewController(nil, for: .secondary) }
        botPage.updateLocation()
    }

    func switchBot() {
        handoff?.cancel()
        guard let source = pages[0].viewControllers.first as? BotPage else { return }
        let returning = source !== botPage
        let destination: BotPage
        if returning {
            destination = botPage
        } else {
            guard let api = remote else {
                selectComputer(from: self) { [weak self] in self?.switchBot() }
                return
            }
            if computerBot == nil { computerBot = BotPage(root: self, api: api) }
            guard let computerBot else { return }
            destination = computerBot
        }
        let key = source.handoffKey
        guard continuity.bound, !key.isEmpty else { showBot(destination); return }
        let original = source.conversationContext
        handoff = source.performTask { [weak self, weak source, weak destination] in
            guard let self, let source, let destination else { return }
            guard source.canHandoff else { throw ServiceError("请等当前回复或附件处理结束再切换") }
            do {
                try await continuity.prepareHandoff(key)
                try Task.checkCancellation()
            } catch BotContinuity.HandoffUnavailable.offline where returning {
                // 只接受同账号设备目录明确标记的离线，权限、冲突和待办错误不能转为本机接续。
                try Task.checkCancellation()
            }
            guard source.conversationContext == original, source.canHandoff, selectedIndex == 0,
                  pages[0].viewControllers.first === source else { return }
            try await destination.selectPeer(key)
            guard !Task.isCancelled, source.conversationContext == original, source.canHandoff,
                  selectedIndex == 0, pages[0].viewControllers.first === source else { return }
            showBot(destination)
        }
    }

    func resetAccount() {
        Native.invalidate()
        botPage.stopWatching()
        botPage = BotPage(root: self, api: API())
        switchComputer([:])
        showBot(botPage)
        refreshConnection()
    }
}

final class DevicePage: ListPage {
    private weak var root: RootTabs?
    private var connecting = false
    private let completion: () -> Void

    init(root: RootTabs, completion: @escaping () -> Void) {
        self.root = root
        self.completion = completion
        super.init("连接电脑")
        source = { [weak self] in
            guard let self, let root = self.root else { return [] }
            let info = try await API().json(.connectionDevices)
            if !info.flag("signedIn") {
                return [Section("", [Item("登录 Coda 账号", "使用和电脑相同的账号", symbol: "person.crop.circle") { [weak self] in
                    guard let self else { return }
                    let settings = SettingsPage(root)
                    settings.onChange = { [weak self] in self?.reload() }
                    navigationController?.pushViewController(settings, animated: true)
                }])]
            }
            let devices = info.rows("devices").filter { !$0.text("deviceId").isEmpty }
            let entries = devices.map { target -> Item in
                let available = target.flag("online") && target.flag("enabled")
                let status = !target.flag("enabled") ? "电脑未开启接力" : target.flag("online") ? "在线" : "离线"
                let name = target.text("name", "电脑")
                let isBotHost = root.continuity.primaryDevice == target.text("deviceId")
                let subtitle = isBotHost ? "Bot 主工作机 · " + status : target.flag("primary") ? "主力机 · " + status : status
                if !available { return Item(name, subtitle, symbol: "desktopcomputer") }
                return Item(name, subtitle, symbol: "desktopcomputer") { [weak self] in
                    self?.connect(target.text("deviceId"))
                }
            }
            var result = [Section("同账号设备", entries, footer: info.text("error").nilIfEmpty ?? "在电脑的「设置 → 设备互联」开启接力。连接电脑不会自动切换手机上的 Bot。")]
            if root.remote != nil {
                result.append(Section("", [Item("断开连接", root.computer.text("name"), symbol: "link.badge.plus") { [weak self] in self?.connect(nil) }]))
            }
            return result
        }
    }
    required init?(coder: NSCoder) { nil }

    private func connect(_ id: String?, discarding page: BotPage? = nil) {
        guard !connecting, let root else { return }
        if let id, id == root.remote?.device {
            dismiss(animated: true, completion: completion)
            return
        }
        if let bot = root.computerBot {
            guard !bot.preparingMessage else {
                showError(ServiceError("请先完成电脑对话中的录音、附件导入或消息发送。"))
                return
            }
            if bot.hasUnsentDraft && bot !== page {
                confirm(id == nil ? "断开电脑？" : "切换电脑？",
                        "当前电脑的对话还有未发送内容。继续将丢弃所有角色和群聊的草稿及附件。",
                        button: "丢弃并继续", destructive: true) { [weak self, weak bot] in
                    guard let self, let bot, self.root?.computerBot === bot else { return }
                    self.connect(id, discarding: bot)
                }
                return
            }
        }
        connecting = true
        root.pauseReconnect()
        isModalInPresentation = true
        tableView.isUserInteractionEnabled = false
        navigationItem.leftBarButtonItem?.isEnabled = false
        navigationItem.prompt = id == nil ? "正在断开…" : "正在连接…"
        performTask { [self] in
            let api = API()
            var applied = false
            defer {
                if !applied, (try? api.validate()) != nil, UIApplication.shared.applicationState == .active {
                    root.refreshConnection()
                }
                connecting = false
                isModalInPresentation = false
                tableView.isUserInteractionEnabled = true
                navigationItem.leftBarButtonItem?.isEnabled = true
                navigationItem.prompt = nil
            }
            if let id {
                _ = try await api.json(.connectionConnect, ["deviceId": id])
                let state = try await api.json(.connectionConnection)
                guard state.text("deviceId") == id, state.text("kind") == "relay" else {
                    throw ServiceError("设备连接已变化，请重新选择")
                }
                root.switchComputer(state)
            } else {
                _ = try await api.json(.connectionDisconnect, [:])
                root.switchComputer(try await api.json(.connectionConnection))
            }
            applied = true
            TouchFeedback.play(.success, from: self)
            dismiss(animated: true) { [completion] in if id != nil { completion() } }
        }
    }
}
