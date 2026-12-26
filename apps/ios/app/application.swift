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
    // 各页在切回前台时就会重连，要赶在它们的请求之前放行，不能等到激活。
    func sceneWillEnterForeground(_ scene: UIScene) { active(true) }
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
    /// 会话一览由 Rust 宿主合并本机与主工作机的会话，这里只保存最近一次结果用于立即显示。
    private var sessionRows: [Record] = []
    private var remoteState: Record = [:]
    private weak var columnList: SessionCards?
    private weak var floatingList: SessionCards?
    private var columnBound: Bool?
    private var remotePortraits: BotPortraits?
    private var portraitsAPI: API?
    /// 电脑推送的新列表修订，下次刷新时不受宿主的 30 秒节流。
    private var announcedRevision: String?
    private var listWatch: Task<Void, Never>?
    private var listWatchAPI: API?
    private var noticeSync: Task<Void, Never>?
    private var noticeSynced = Date.distantPast
    /// 只决定界面是否先引导登录；nil 表示尚未读取。绑定与授权仍以宿主为准。
    private(set) var signedIn: Bool?
    private var accountRefresh: Task<Void, Never>?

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
                    split.setViewController(nav, for: .secondary)
                } else {
                    split.setViewController(nav, for: .primary)
                }
                return split
            }
        }
        syncSessionColumn()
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
            self?.syncSessionColumn()
            self?.reloadSessions()
            self?.watchRemoteList()
        }
        // 先读宿主缓存，会话栏第一次打开时就有内容。
        Task { [weak self] in _ = try? await self?.loadSessions(refresh: false) }
        refreshConnection()
        refreshAccount()
        NotificationCenter.default.addObserver(self, selector: #selector(pauseSync), name: UIApplication.didEnterBackgroundNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(refreshConnection),
                                               name: UIApplication.didBecomeActiveNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(refreshAccount),
                                               name: UIApplication.didBecomeActiveNotification, object: nil)
    }

    @objc func refreshAccount() {
        accountRefresh?.cancel()
        accountRefresh = Task { [weak self] in
            guard let status = try? await API().json(.desktopAccountStatus), !Task.isCancelled, let self else { return }
            let value = status.flag("signedIn")
            guard value != signedIn else { return }
            signedIn = value
            botPage.updateLocation()
            botPage.checkSearchOffer()
            computerBot?.updateLocation()
        }
    }

    /// 未登录时的入口直接进入登录流程，成功后关闭设置页。
    func signIn(from page: UIViewController) {
        let settings = SettingsPage(self)
        settings.signsInOnOpen = true
        page.sheet(settings)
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

    private func sessionColumn() -> UINavigationController {
        let panel = sessionPanel(column: true)
        panel.perform = { [weak self] destination in self?.routeSession(destination) }
        let navigation = UINavigationController(rootViewController: panel)
        navigation.setNavigationBarHidden(true, animated: false)
        return navigation
    }

    /// 绑定状态变化时重建 iPad 左栏，筛选只在绑定主工作机后出现。
    private func syncSessionColumn() {
        guard let split = columns.first else { return }
        let bound = continuity.primaryDevice != nil
        guard bound != columnBound else { return }
        columnBound = bound
        split.setViewController(sessionColumn(), for: .primary)
    }

    // MARK: 会话一览

    private var scopeKey: String { "botSessionScope." + (continuity.primaryDevice ?? "") }
    /// 「全部 · 本机 · 远端」按主工作机记住。未绑定时只有本机会话。
    var sessionScope: String {
        get { continuity.primaryDevice == nil ? "all" : UserDefaults.standard.string(forKey: scopeKey) ?? "all" }
        set { UserDefaults.standard.set(newValue, forKey: scopeKey) }
    }
    private var computerName: String { computer.text("name", "电脑") }
    private var currentSession: String {
        guard let owner = sessionOwner, !owner.handoffKey.isEmpty else { return "" }
        return (owner === botPage ? "local:" : "remote:") + owner.handoffKey
    }
    private var sessionSubtitle: String {
        guard continuity.primaryDevice != nil else { return "本机" }
        switch remoteState.text("state") {
        case "offline": return computerName + "离线"
        case "connecting", "unbound": return "正在连接" + computerName
        default: return "本机与" + computerName
        }
    }

    private func fetchSessions(scope: String, refresh: Bool) async throws -> Record {
        let api = API()
        var query = ["scope": scope]
        if refresh { query["refresh"] = "1" }
        if refresh, let revision = announcedRevision { query["revision"] = revision }
        let result = try await api.json(.botSessions, query: query)
        try api.validate()
        return result
    }

    /// 不带 refresh 时宿主立即用缓存返回；带上时向电脑校验列表修订，30 秒内校验过则不再请求。
    @discardableResult
    func loadSessions(refresh: Bool) async throws -> [Record] {
        let result = try await fetchSessions(scope: sessionScope, refresh: refresh)
        sessionRows = result.rows("sessions")
        remoteState = result.object("remote")
        if refresh, remoteState.text("revision") == announcedRevision { announcedRevision = nil }
        if let api = remote, api.device == continuity.primaryDevice {
            if portraitsAPI != api {
                remotePortraits = BotPortraits(api: api)
                portraitsAPI = api
            }
            remotePortraits?.update(directory: remoteState.text("directory"),
                                    bots: sessionRows.filter { $0.text("side") == "remote" })
        } else {
            remotePortraits = nil
            portraitsAPI = nil
        }
        return sessionRows
    }

    func sessionPanel(column: Bool) -> SessionPanel {
        let bound = continuity.primaryDevice != nil
        let panel = SessionPanel(column: column, location: sessionSubtitle, scope: bound ? sessionScope : nil)
        let list = panel.cards
        list.portraits = botPage.portraits
        list.remotePortraits = remotePortraits
        list.choose = { [weak panel] destination in panel?.perform?(destination) }
        if column { columnList = list } else { floatingList = list }
        list.sections = list.entries(sessionRows, current: currentSession, computer: computerName)
        list.source = { [weak self, weak list] in
            guard let self, let list else { return [] }
            if sessionRows.isEmpty, (try? await loadSessions(refresh: false)) != nil, list.sections.isEmpty {
                list.sections = list.entries(sessionRows, current: currentSession, computer: computerName)
                list.tableView.backgroundView = nil
            }
            try await loadSessions(refresh: true)
            try Task.checkCancellation()
            list.remotePortraits = remotePortraits
            return list.entries(sessionRows, current: currentSession, computer: computerName)
        }
        panel.scopeChanged = { [weak self] scope in
            guard let self else { return }
            sessionScope = scope
            reloadSessions()
        }
        return panel
    }

    func reloadSessions() {
        columnList?.reload()
        floatingList?.reload()
    }

    /// 主工作机签名通道就绪后订阅它的列表变化通知，取代定时刷新列表和对话同步。
    private func watchRemoteList() {
        guard let api = remote, api.device == continuity.primaryDevice, continuity.signedChannel(for: api) == true,
              UIApplication.shared.applicationState == .active else { return }
        guard listWatch == nil || listWatchAPI != api else { return }
        listWatch?.cancel()
        listWatchAPI = api
        listWatch = Task { [weak self] in
            var failures = 0
            defer { self?.continuity.notified = false }
            while !Task.isCancelled {
                guard let self, remote == api, continuity.signedChannel(for: api) == true,
                      UIApplication.shared.applicationState == .active else { break }
                let started = Date()
                do {
                    try await api.stream(.botRelayEvents, ["revision": remoteState.text("revision")],
                                         onOpen: { [weak self] in self?.continuity.notified = true }) { [weak self] event in
                        guard event.text("type") == "list" else { return }
                        failures = 0
                        self?.remoteListChanged(event.text("revision"))
                    }
                    // 很快就被关闭的流按失败退避，长时间在线后断开则立即重连。
                    failures = Date().timeIntervalSince(started) < 10 ? failures + 1 : 0
                } catch let error as ServiceError where [401, 403, 404].contains(error.status) {
                    break
                } catch is CancellationError {
                    break
                } catch {
                    failures += 1
                }
                continuity.notified = false
                if failures > 0 { try? await Task.sleep(for: .seconds(min(60, 1 << min(failures, 6)))) }
            }
            if self?.listWatchAPI == api {
                self?.listWatch = nil
                self?.listWatchAPI = nil
            }
        }
    }

    private func stopRemoteList() {
        listWatch?.cancel()
        listWatch = nil
        noticeSync?.cancel()
        noticeSync = nil
        listWatchAPI = nil
        continuity.notified = false
    }

    private func remoteListChanged(_ revision: String) {
        guard !revision.isEmpty, revision != remoteState.text("revision") else { return }
        announcedRevision = revision
        if columnList?.isViewLoaded == true || floatingList?.isViewLoaded == true {
            reloadSessions()
        } else {
            Task { [weak self] in _ = try? await self?.loadSessions(refresh: true) }
        }
        // 电脑上的会话变了，让本机副本尽快合并。通知密集时 30 秒内最多同步一次，最后一次延后不丢。
        guard noticeSync == nil else { return }
        let wait = max(0, 30 - Date().timeIntervalSince(noticeSynced))
        noticeSync = Task { [weak self] in
            if wait > 0 { try? await Task.sleep(for: .seconds(wait)) }
            guard let self, !Task.isCancelled else { return }
            noticeSync = nil
            noticeSynced = Date()
            continuity.afterTurn()
        }
    }

    /// 只更新选中标记，不重新请求。
    func markCurrentSession() {
        for list in [columnList, floatingList].compactMap({ $0 }) where list.isViewLoaded {
            list.sections = list.entries(sessionRows, current: currentSession, computer: computerName)
        }
    }

    func routeSession(_ destination: SessionDestination) {
        guard presentedViewController == nil else { return }
        switch destination {
        case .settings:
            sheet(SettingsPage(self))
        case .create:
            // 新建会话的执行端取当前筛选，「全部」时归本机。
            let page: BotPage
            if sessionScope == "remote" {
                do { page = try remotePage() } catch { showError(error); return }
            } else { page = botPage }
            chooseModule(.bot)
            if sessionOwner !== page { showBot(page) }
            page.openSession(.create)
        case .conversation(let file):
            chooseModule(.bot)
            if sessionOwner !== botPage { showBot(botPage) }
            botPage.open(file: file)
        case .remote(let file):
            let page: BotPage
            do { page = try remotePage() } catch {
                showError(error)
                if continuity.primaryDevice != nil && remote == nil { resumePrimary(from: self) }
                return
            }
            chooseModule(.bot)
            if sessionOwner !== page { showBot(page) }
            let card = sessionRows.first { $0.text("side") == "remote" && $0.text("file") == file }
            page.open(file: file, card: card, directory: remoteState.text("directory").nilIfEmpty)
        }
    }

    /// 远端会话只由主工作机执行。连上主工作机后才创建对应的对话页。
    private func remotePage() throws -> BotPage {
        guard let primary = continuity.primaryDevice else { throw ServiceError("请先绑定主工作机") }
        guard let api = remote, api.device == primary else {
            throw ServiceError("主工作机未连接")
        }
        if let computerBot, computerBot.api == api { return computerBot }
        computerBot?.stopWatching()
        let page = BotPage(root: self, api: api)
        computerBot = page
        return page
    }

    /// 改执行端：宿主先单独对齐这段对话，再在另一端打开。草稿不跨端，切换前需先发送或清空。
    func moveSession(_ key: String, to side: String, from page: BotPage) {
        guard !key.isEmpty, sessionOwner === page else { return }
        guard page.canHandoff else {
            page.showError(ServiceError("回复或附件处理中，稍后再切换"))
            return
        }
        guard !page.hasComposerDraft else {
            page.showError(ServiceError("请先发送或清空草稿"))
            return
        }
        let original = page.conversationContext
        page.performTask { [weak self, weak page] in
            guard let self else { return }
            let destination: BotPage
            if side == "remote" { destination = try remotePage() } else { destination = botPage }
            _ = try await API().json(.botSessionLocation, ["key": key, "side": side])
            let rows = try await fetchSessions(scope: "all", refresh: true).rows("sessions")
            guard let page, page.conversationContext == original, sessionOwner === page else { return }
            guard let target = rows.first(where: { $0.text("key") == key && $0.text("side") == side }) else {
                throw ServiceError(side == "remote" ? "电脑上还没有这段对话" : "手机上还没有这段对话")
            }
            TouchFeedback.play(.success, from: page)
            if let model = page.modelId.nilIfEmpty { destination.carriedModel[target.text("file")] = model }
            showBot(destination)
            if side == "remote" {
                destination.open(file: target.text("file"), card: target,
                                 directory: remoteState.text("directory").nilIfEmpty)
            } else {
                destination.open(file: target.text("file"))
            }
            reloadSessions()
        }
    }

    private func showBot(_ page: BotPage) {
        sessionOwner = page
        pages[0].setViewControllers([page], animated: false)
        columns.first?.show(.secondary)
        page.updateLocation()
        markCurrentSession()
    }

    @objc private func pauseSync() {
        connectionRefresh?.cancel()
        stopRemoteList()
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
        syncSessionColumn()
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
        openingModule?.cancel()
        guard let index = ClientProduct.allCases.firstIndex(of: product) else { return }
        if product == .bot { selectedIndex = index; return }
        guard remote != nil else {
            if product == .harness, let primary = continuity.primaryDevice {
                openPrimary(primary, index)
            } else {
                selectComputer(from: self) { [weak self] in self?.openModule(index) }
            }
            return
        }
        openModule(index)
    }

    /// Harness 默认接力主工作机（HD-D1）：直接连上再打开，连不上才让用户选电脑。
    /// 任务放在 connectionRefresh：切换电脑会取消 openingModule。
    private func openPrimary(_ primary: String, _ index: Int) {
        pauseReconnect()
        connectionRefresh = performTask(feedbackOnError: false) { [weak self] in
            guard let self else { return }
            do {
                let api = API()
                let current = try await api.json(.connectionConnection)
                if current.text("botPrimaryDevice") == primary, current.text("mode") == "local" {
                    try await connectPrimary(primary, using: api)
                } else {
                    applyConnection(current)
                }
            } catch is CancellationError {
                return
            } catch {
                if Task.isCancelled { return }
                refreshConnection()
            }
            if remote != nil {
                openModule(index)
            } else {
                selectComputer(from: self) { [weak self] in self?.openModule(index) }
            }
        }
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
                if !module.enabled { throw ServiceError("请在电脑上启用 \(product.title)") }
                // 接力直达（工程页合并会话、新建窗口）需要电脑端接力协议 2。
                if product == .harness && (!host.nativeRelay || (host.harnessRelay ?? 0) < 2) {
                    throw ServiceError("请更新电脑端 Coda")
                }
            } catch let e as ServiceError where e.status == 404 {
                if product == .harness { throw ServiceError("请更新电脑端 Coda") }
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
        syncSessionColumn()
        reloadSessions()
    }

    func resetAccount() {
        signedIn = nil
        Native.invalidate()
        sidebar.sourceChanged()
        botPage.stopWatching()
        botPage = BotPage(root: self, api: API())
        sessionRows = []
        remoteState = [:]
        switchComputer([:])
        showBot(botPage)
        refreshConnection()
        refreshAccount()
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
                return [Section("", [Item("登录 Coda", "与电脑同一账号", symbol: "person.crop.circle") { [weak self] in
                    guard let self else { return }
                    let settings = SettingsPage(root)
                    settings.signsInOnOpen = true
                    settings.onChange = { [weak self] in self?.reload() }
                    navigationController?.pushViewController(settings, animated: true)
                }])]
            }
            let devices = info.rows("devices").filter { !$0.text("deviceId").isEmpty }
            let entries = devices.map { target -> Item in
                let available = target.flag("online") && target.flag("enabled")
                let status = !target.flag("enabled") ? "未开启接力" : target.flag("online") ? "在线" : "离线"
                let name = target.text("name", "电脑")
                let isBotHost = root.continuity.primaryDevice == target.text("deviceId")
                let subtitle = isBotHost ? "主工作机 · " + status : target.flag("primary") ? "主力机 · " + status : status
                if !available { return Item(name, subtitle, symbol: "desktopcomputer") }
                return Item(name, subtitle, symbol: "desktopcomputer") { [weak self] in
                    self?.connect(target.text("deviceId"))
                }
            }
            let guide = devices.contains { $0.flag("enabled") } ? nil : "在电脑「设置 → 设备互联」开启接力"
            var result = [Section("同账号设备", entries, footer: info.text("error").nilIfEmpty ?? guide)]
            if root.remote != nil {
                result.append(Section("", [Item("断开连接", root.computer.text("name"), symbol: "xmark.circle") { [weak self] in self?.connect(nil) }]))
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
                showError(ServiceError("录音、导入或发送进行中，请稍后"))
                return
            }
            if bot.hasUnsentDraft && bot !== page {
                confirm(id == nil ? "断开电脑？" : "切换电脑？",
                        "未发送的草稿和附件会丢弃。",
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
