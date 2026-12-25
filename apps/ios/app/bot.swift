import CryptoKit
import UIKit

final class BotPage: ConversationPage, UIGestureRecognizerDelegate {
    private weak var root: RootTabs?
    private var bots: [Record] = [] {
        didSet { portraits?.update(directory: directory, bots: bots) }
    }
    private var current: Record = [:]
    private var directory = ""
    private var draft: [String: (String, [Attachment])] = [:]
    private var files: [Attachment] = []
    private var importing = false
    private var syncPending = false
    private var refreshCurrent = false
    private weak var welcome: Welcome?
    private weak var attachmentPicker: UIViewController?
    private var queued: [String: Task<Void, Never>] = [:]
    private final class Delivery {
        enum Phase { case uploading, opening, running }
        let signed: Bool
        var phase = Phase.uploading
        var stopped = false
        init(signed: Bool) { self.signed = signed }
    }
    private var sending: [String: Delivery] = [:]
    private var turnChannel: [String: Bool] = [:]
    private var restoring: Task<Void, Never>?
    private let location = UIButton(type: .system)
    private let speech = SpeechInput()
    private var catalogTasks: [String: (model: String, task: Task<Void, Never>)] = [:]
    private var catalogErrors: [String: String] = [:]
    private var displayedKernel: (id: String, menu: UUID)?
    private var pendingKernel: (id: String, session: UUID, revision: UUID)?
    private var writingKernel = false
    private var selectionRevision = UUID()
    private var nativeMenu: [String: NativeMenu] = [:]
    private var localEffort = ""
    private var native: Bool { kernel == "codex" || kernel == "agy" }
    private var menuKey: String { kernelKey + "." + kernel }

    private struct NativeMenu {
        var catalog: ClientKernelCatalog?
        var model = ""
        var effort = ""
        var loadedAt = Date.distantPast
        var selected: ClientKernelModel? { catalog?.models.first { $0.key == model } }
        var title: String {
            if model == "ask" { return "发送前选择" }
            if model.isEmpty { return "沿用当前模型" }
            return selected?.name ?? "模型已失效"
        }
        var levels: [ClientKernelChoice] {
            guard let catalog, !model.isEmpty else { return [] }
            return model == catalog.model ? catalog.efforts : selected?.levels ?? []
        }
    }

    private let kernels = [("codacli", "Coda", "moduleBot"), ("codex", "Codex", "kernelCodex"),
                           ("agy", "Antigravity", "modelAntigravity")]
    private var kernelKey: String { "botLocalKernel." + (api.device ?? "") + "." + currentFile }
    /// 远端单聊的内核与原生模型以电脑为准，随会话一览和快照下发，手机不另存。
    private var remoteKernel: [String: String] = [:]
    private var inheritedModel: [String: String] = [:]
    /// 远端单聊已取到的完整历史，轮询时只取尾部再按序号接上。
    private var remoteMessages: [String: [Record]] = [:]
    private var kernel: String {
        guard api.device != nil, !room, let id = remoteKernel[currentFile],
              id == "codexCoda" || kernels.contains(where: { $0.0 == id }) else { return "codacli" }
        return id
    }
    private var kernelFamily: String { kernel == "codexCoda" ? "codex" : kernel }
    private var dictation: UUID?
    private var heldMic = false
    private var finishingSpeech: Task<Void, Never>?
    private var paperclip: UIButton!
    private let attachmentStrip = AttachmentStrip()
    private var generation = UUID() {
        didSet {
            catalogTasks.values.forEach { $0.task.cancel() }
            catalogTasks.removeAll()
            catalogErrors.removeAll()
            catalog.removeAll()
            displayedKernel = nil
            pendingKernel = nil
            if !modelMenu.isHidden { modelMenu.contextMenuInteraction?.dismissMenu() }
        }
    }
    private var latestSequence = 0
    /// 执行端能在回合中向手机查询位置、附近地点和天气。旧版电脑会拒绝带有此声明的消息，
    /// 按设备记住上次读到的结果，从会话栏直达后立即发送也能用。
    private var phoneKey: String { selectionKey + ".deviceTools" }
    private var asksPhone: Bool { api.device == nil || UserDefaults.standard.bool(forKey: phoneKey) }
    private var roomMembers: [Record] = []
    private var posting = false
    private var removing = false
    private var removalContext: UUID?
    var room: Bool { current["members"] is [String] }
    var hasComposerDraft: Bool { !field.text.isEmpty || !files.isEmpty }
    var currentFile: String { current.text("file") }
    override var allowAppend: Bool { room && !posting }
    override var hasInput: Bool { !removing && !posting && !importing && dictation == nil && (!field.text.trimmed.isEmpty || !files.isEmpty) }
    private var titleWidth: NSLayoutConstraint!
    /// 切换执行端时从原页面带来的模型，按会话文件记。
    var carriedModel: [String: String] = [:]
    private var selectionKey: String { "bot." + (api.device ?? "local") }

    init(root: RootTabs, api: API) {
        self.root = root
        super.init(api)
        portraits = BotPortraits(api: api)
        title = "Coda"
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        // 左侧按钮与右侧两个按钮连同间距约占 220 点，其余给标题。
        let width = min(320, max(110, view.bounds.width - 220))
        if titleWidth.constant != width { titleWidth.constant = width }
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        navigationItem.leftBarButtonItem = buttonItem("sidebar.left", "会话与设置") { [weak self] in
            guard let self else { return }
            if let split = splitViewController, !split.isCollapsed {
                if split.displayMode == .secondaryOnly { split.show(.primary) } else { split.hide(.primary) }
            } else { root?.openSessions() }
        }
        navigationItem.rightBarButtonItems = [
            buttonItem("square.and.pencil", "新建角色或群聊") { [weak self] in self?.create() },
            buttonItem("ellipsis", "会话选项") { [weak self] in self?.options() }
        ]
        titleWidth = placeHeading(location, in: self, width: 190)
        location.enableTouchMenu()
        // 未登录时标题不弹菜单，轻点直接登录。
        location.addAction(UIAction { [weak self] _ in
            guard let self, let root, root.signedIn == false else { return }
            TouchFeedback.play(.tap)
            root.signIn(from: self)
        }, for: .primaryActionTriggered)
        registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { (page: BotPage, _: UITraitCollection) in
            page.updateLocation()
            page.updatePrompt()
            if page.welcome != nil { page.showWelcome() }
        }
        paperclip = addTool("plus", "附件", leading: true) {}
        paperclip.enableTouchMenu()
        composer.insertArrangedSubview(attachmentStrip, at: 0)
        attachmentStrip.preview = { [weak self] path in
            guard let self, let file = files.first(where: { $0.path == path }) else { return }
            withAttachmentContext { [weak self] token in
                let page = try await Preview.make(file.data, name: file.name)
                guard let self, token == generation, files.contains(where: { $0.path == path }),
                      viewIfLoaded?.window != nil, presentedViewController == nil else { return }
                present(page, animated: true)
            }
        }
        attachmentStrip.remove = { [weak self] path in
            guard let self, let index = files.firstIndex(where: { $0.path == path }) else { return }
            files.remove(at: index)
            configureAttachments()
            updateActions()
        }
        field.accessibilityCustomActions = [UIAccessibilityCustomAction(name: "开始语音输入") { [weak self] _ in
            guard let self, canDictate else { return false }
            dictate()
            return true
        }]
        let hold = UILongPressGestureRecognizer(target: self, action: #selector(holdMic))
        hold.minimumPressDuration = 0.32
        hold.allowableMovement = 14
        hold.delegate = self
        // 录音时文字区会淡出。由始终可见的外层接收松手和取消。
        surface.addGestureRecognizer(hold)
        surface.finish.addAction(UIAction { [weak self] _ in self?.finishSpeech() }, for: .touchUpInside)
        configureAttachments()
        updateLocation()
        canWrite = false
        NotificationCenter.default.addObserver(self, selector: #selector(pauseSpeech), name: UIApplication.didEnterBackgroundNotification, object: nil)
        reload()
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        stopSpeech()
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        // 看不见的远端单聊不占用电脑的观看流，回来时重新订阅。
        if api.device != nil, !room, !busy, !currentFile.isEmpty, queued[currentFile] == nil {
            liveTask?.cancel()
            liveTask = nil
        }
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        if api.device != nil, !room, liveTask == nil, !currentFile.isEmpty, queued[currentFile] == nil,
           root?.continuity.signedChannel(for: api) == true { observe() }
    }

    override func stopWatching() {
        super.stopWatching()
        portraits?.update(directory: "", bots: [])
        (attachmentPicker as? VoiceClipPage)?.discard()
        attachmentPicker = nil
        importing = false
        generation = UUID()
        stopSpeech()
        restoring?.cancel()
        queued.values.forEach { $0.cancel() }
        queued.removeAll()
        sending.removeAll()
        turnChannel.removeAll()
    }

    private func identity(_ bot: Record) -> String {
        bot.flag("isDefault") ? "default" : bot.text("storeId")
    }

    var handoffKey: String { identity(current) }
    var preparingMessage: Bool {
        !queued.isEmpty || posting || importing || attachmentPicker != nil || dictation != nil
    }

    var hasUnsentDraft: Bool {
        if !field.text.isEmpty || !files.isEmpty { return true }
        return draft.contains { file, value in
            file != currentFile && (!value.0.isEmpty || !value.1.isEmpty)
        }
    }

    var canHandoff: Bool {
        !removing && !currentFile.isEmpty && !busy && !posting && !importing && attachmentPicker == nil
            && dictation == nil && presentedViewController == nil
    }

    override func textViewDidEndEditing(_ textView: UITextView) {
        super.textViewDidEndEditing(textView)
        if syncPending { syncChanged([]) }
    }

    func syncChanged(_ changed: Set<String>, refreshAll: Bool = false) {
        guard isViewLoaded else { return }
        updateLocation()
        if refreshAll || !changed.isEmpty {
            syncPending = true
            refreshCurrent = refreshAll || refreshCurrent || changed.contains(handoffKey)
        }
        guard syncPending, !removing, !busy, !posting, !importing, queued.isEmpty, dictation == nil,
              attachmentPicker == nil, presentedViewController == nil, !field.isFirstResponder else { return }
        syncPending = false
        root?.reloadSessions()
        reload(fromSync: true)
    }

    override func pickModel() {
        guard api.device != nil, !room else { super.pickModel(); return }
        guard modelButton.isEnabled, !modelButton.isHidden else { return }
        TouchFeedback.play(.tap)
        let session = generation, token = modelMenu.presentation
        displayedKernel = nil
        modelMenu.menu = UIMenu(identifier: UIMenu.Identifier(rawValue: token.uuidString), children: kernels.map { entry in
            let logo = fittedImage(UIImage(named: entry.2), 22)
            return UIAction(title: entry.1, image: logo, attributes: .keepsMenuPresented,
                            state: entry.0 == (pendingKernel?.id ?? kernelFamily) ? .on : .off) { [weak self] _ in
                guard let self, generation == session, modelButton.isEnabled, !room,
                      attachmentPicker == nil, token == modelMenu.presentation else { return }
                TouchFeedback.play(.selection)
                if entry.0 != kernelFamily && root?.continuity.signedChannel(for: api) != true {
                    modelMenu.contextMenuInteraction?.dismissMenu()
                    if root?.continuity.bound == true { showError(ServiceError("主工作机连接中，稍后再切换")) }
                    else { root?.bindBot(from: self) }
                    return
                }
                displayedKernel = (entry.0, token)
                selectionRevision = UUID()
                if writingKernel || entry.0 != kernelFamily {
                    pendingKernel = (entry.0, session, selectionRevision)
                    if !writingKernel {
                        writingKernel = true
                        updateActions()
                        Task { [weak self] in await self?.commitKernelChoices() }
                    }
                }
                Task { @MainActor [weak self] in self?.showCatalogs() }
            }
        })
        modelMenu.reveal()
        // 真人打开内核菜单才启动原生查询。同一会话快速重开复用在途请求。
        refreshCatalog("codacli")
        if root?.continuity.signedChannel(for: api) == true {
            refreshCatalog("codex")
            refreshCatalog("agy")
        }
    }

    private func refreshCatalog(_ id: String) {
        let session = generation, file = currentFile, key = kernelKey + "." + id
        let previous = nativeMenu[key] ?? NativeMenu()
        let selected = previous.model == "ask" ? nil : previous.model.nilIfEmpty
        if let active = catalogTasks[id] {
            guard active.model != previous.model else { return }
            active.task.cancel()
        }
        catalogErrors[id] = nil
        let task = Task { [weak self, api] in
            defer {
                if let self, generation == session, !Task.isCancelled {
                    catalogTasks[id] = nil
                    if displayedKernel?.id == id || (id == "codacli" && displayedKernel?.id == "codex") {
                        showCatalogs()
                    }
                }
            }
            do {
                if id == "codacli" {
                    let models = try await api.models()
                    guard let self, generation == session, !Task.isCancelled else { return }
                    catalog = models
                    if models.isEmpty { catalogErrors[id] = "电脑账号没有可用模型" }
                } else {
                    let query = ClientKernelQuery(sessionFile: file, localKernel: id, kernelModel: selected)
                    let result: ClientKernelCatalog = try await api.typed(.botRelayKernelCatalog, body: query.fields())
                    guard let self, generation == session, !Task.isCancelled, result.kernel == id,
                          root?.continuity.signedChannel(for: api) == true else { return }
                    let current = nativeMenu[key] ?? NativeMenu()
                    guard current.loadedAt == previous.loadedAt, current.model == previous.model else { return }
                    var updated = NativeMenu(catalog: result, model: current.model, loadedAt: Date())
                    updated.effort = updated.levels.first { $0.key == current.effort }?.key ?? ""
                    nativeMenu[key] = updated
                    if kernel == id { showModelName(); configureAttachmentMenu() }
                }
            } catch is CancellationError {
            } catch {
                guard let self, generation == session, !Task.isCancelled else { return }
                catalogErrors[id] = error.localizedDescription
            }
        }
        catalogTasks[id] = (previous.model, task)
    }

    private func showCatalogs() {
        guard let (id, token) = displayedKernel, token == modelMenu.presentation,
              let entry = kernels.first(where: { $0.0 == id }), (try? api.validate()) != nil else { return }
        let signed = root?.continuity.signedChannel(for: api) == true
        let ready = !writingKernel && kernelFamily == id && modelButton.isEnabled && (id == "codacli" || signed)
        var rows: [UIMenuElement] = []
        if id != "codacli" && signed {
            rows = nativeActions(for: id)
        }
        if id != "agy" {
            var account: [UIMenuElement] = []
            if !catalog.isEmpty {
                account = (try? modelChoices(catalog)) ?? []
            }
            if let error = catalogErrors["codacli"] {
                account.append(UIAction(title: error, image: icon("exclamationmark.circle"), attributes: .disabled) { _ in })
            }
            if !account.isEmpty {
                if id == "codex" { rows.append(UIMenu(title: "Coda 模型", options: .displayInline, children: account)) }
                else { rows += account }
            }
        }
        if rows.isEmpty {
            guard catalogTasks[id] != nil else { modelMenu.contextMenuInteraction?.dismissMenu(); return }
            rows = [UIAction(title: entry.1, image: icon("hourglass"), attributes: .disabled) { _ in }]
        }
        if !ready { disableChoices(rows) }
        let rootId = UIMenu.Identifier(rawValue: token.uuidString)
        modelMenu.contextMenuInteraction?.updateVisibleMenu { menu in
            guard menu.identifier == rootId else { return menu }
            return UIMenu(title: entry.1, identifier: rootId, children: rows)
        }
    }

    private func disableChoices(_ rows: [UIMenuElement]) {
        for row in rows {
            if let menu = row as? UIMenu { disableChoices(menu.children) }
            else if let action = row as? UIAction { action.attributes = .disabled }
        }
    }

    // 已发出的写请求必须结束后再写下一项，期间只保留最后一次点击。
    private func commitKernelChoices() async {
        defer {
            writingKernel = false
            updateActions()
            updateLocation()
            showCatalogs()
            root?.reloadSessions()
        }
        while let choice = pendingKernel {
            do {
                try await writeKernel(choice.id)
            } catch {
                guard generation == choice.session, pendingKernel?.revision == choice.revision else { continue }
                displayedKernel = nil
                modelMenu.contextMenuInteraction?.dismissMenu()
                showError(error)
            }
            guard pendingKernel?.revision == choice.revision else { continue }
            pendingKernel = nil
            if viewIfLoaded?.window != nil, !busy, !room, queued[currentFile] == nil { observe() }
        }
    }

    private func setRemoteKernel(_ id: String?, for file: String) {
        guard remoteKernel[file] != id else { return }
        inheritedModel[file] = nil
        remoteKernel[file] = id
    }

    private func switchKernel(_ id: String) async throws {
        guard !writingKernel else { throw CancellationError() }
        let previous = changingModel
        changingModel = true
        updateActions()
        defer { changingModel = previous; updateActions() }
        try await writeKernel(id)
        updateLocation()
        root?.reloadSessions()
    }

    private func writeKernel(_ id: String) async throws {
        let file = currentFile, token = generation, key = kernelKey
        guard !room, !busy, canWrite, root?.continuity.signedChannel(for: api) == true else {
            throw ServiceError("当前无法切换主工作机内核")
        }
        let result = try await api.json(.botRelayKernel, ["sessionFile": file, "kernel": id])
        guard generation == token, kernelKey == key else { throw CancellationError() }
        guard result.text("kernel") == id else { throw ServiceError("主工作机未切换到所选内核") }
        setRemoteKernel(id, for: file)
    }

    private func showModelName() {
        if room {
            showModel("", title: "群成员", symbol: "person.2.fill")
            return
        }
        let entry = kernels.first { $0.0 == kernelFamily } ?? kernels[0]
        let title: String
        let image: UIImage?
        if native {
            let menu = nativeMenu[menuKey] ?? NativeMenu()
            let level = menu.levels.first { $0.key == menu.effort }?.name
            // 未另选模型时显示电脑上这段对话最近用的原生模型。
            let inherited = menu.model.isEmpty ? inheritedModel[currentFile].map { id in
                menu.catalog?.models.first { $0.key == id }?.name ?? id
            } : nil
            title = (inherited ?? menu.title) + (level.map { " · " + $0 } ?? "")
            image = ModelIcon.image(for: menu.model.isEmpty ? inheritedModel[currentFile] ?? "" : menu.model)
                ?? ModelIcon.image(for: menu.selected?.name ?? inherited ?? "")
        } else {
            let modelTitle = modelId.isEmpty ? "选择模型" : modelName(modelId)
            title = [modelTitle, localEffort.isEmpty ? nil : HarnessEffort.label(localEffort)].compactMap { $0 }.joined(separator: " · ")
            image = ModelIcon.image(for: modelId) ?? ModelIcon.image(for: modelTitle)
        }
        let label = api.device == nil ? title : entry.1 + "，" + title
        modelButton.configuration?.image = fittedImage(image ?? UIImage(named: entry.2), 22)
        modelButton.accessibilityLabel = label
        modelButton.toolTip = label
    }

    private func nativeActions(for target: String) -> [UIMenuElement] {
        let context = modelContext, key = kernelKey + "." + target
        let problem = catalogErrors[target]
        let menu = nativeMenu[key] ?? NativeMenu()
        func option(_ title: String, _ id: String, effort: Bool = false) -> UIAction {
            UIAction(title: title, state: kernel == target && (effort ? menu.effort : menu.model) == id ? .on : .off) { [weak self] _ in
                guard let self, modelContext == context, modelButton.isEnabled, !writingKernel, kernelFamily == target,
                      root?.continuity.signedChannel(for: api) == true else { return }
                func valid(_ current: NativeMenu) -> Bool {
                    if effort { return current.model == menu.model && current.levels.contains { $0.key == id } }
                    return id.isEmpty || id == "ask" || current.catalog?.models.contains { $0.key == id } == true
                }
                TouchFeedback.play(.selection)
                performTask { [weak self] in
                    guard let self, modelContext == context, modelButton.isEnabled, !writingKernel else { return }
                    if kernel != target {
                        guard valid(nativeMenu[key] ?? NativeMenu()) else { throw ServiceError("模型目录已变化，请重新选择") }
                        try await switchKernel(target)
                    }
                    var selected = nativeMenu[key] ?? NativeMenu()
                    guard valid(selected) else { throw ServiceError("模型目录已变化，请重新选择") }
                    if effort { selected.effort = id }
                    else if selected.model != id {
                        selected.model = id
                        selected.effort = id == selected.catalog?.model ? (selected.catalog?.effort ?? "") : ""
                    }
                    nativeMenu[key] = selected
                    showModelName()
                    configureAttachmentMenu()
                }
            }
        }
        let ask = option("发送前选择", "ask")
        var rows: [UIMenuElement] = [
            UIMenu(options: .displayInline, children: [option("沿用当前模型", ""), ask])
        ]
        if let problem {
            rows.append(UIAction(title: problem, image: icon("exclamationmark.circle"), attributes: .disabled) { _ in })
        }
        if kernel == target && !menu.levels.isEmpty {
            rows.append(UIMenu(title: "推理强度", image: icon("slider.horizontal.3"), options: .singleSelection,
                               children: menu.levels.map { option($0.name, $0.key, effort: true) }))
        }
        let models = menu.catalog?.models ?? []
        if !models.isEmpty {
            rows.append(UIMenu(title: target == "agy" ? "Antigravity" : "Codex", options: .displayInline,
                               children: models.map { model in
                let choice = option(model.name, model.key)
                choice.image = ModelIcon.image(for: model.key) ?? ModelIcon.image(for: model.name)
                switch (model.image, model.audio) {
                case (true, true): choice.subtitle = "图片、音频和文本文件"
                case (true, _): choice.subtitle = "图片和文本文件"
                case (_, true): choice.subtitle = "音频和文本文件"
                default: break
                }
                return choice
            }))
        }
        return rows
    }

    func updateLocation() {
        guard isViewLoaded else { return }
        let local = api.device == nil
        let device = root?.computer ?? [:]
        showModelName()
        configureAttachmentMenu()
        var config = UIButton.Configuration.plain()
        config.title = current.text("name", "Coda")
        config.subtitle = local ? "本机" : "\(device.text("name", "电脑")) · \(device.flag("online", true) ? device.text("transport") == "lan" ? "内网" : "接力" : "离线")"
        if !local && kernel != "codacli" {
            config.subtitle = device.text("name", "电脑") + " · " + (kernels.first { $0.0 == kernelFamily }?.1 ?? "Coda")
        } else if local && root?.continuity.ready == true {
            config.subtitle = "本机 · " + (root?.continuity.status ?? "")
        }
        config.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { input in
            var output = input
            output.font = UIFontMetrics(forTextStyle: .headline).scaledFont(for: .systemFont(ofSize: 16, weight: .semibold), maximumPointSize: 18)
            return output
        }
        let signedOut = root?.signedIn == false
        config.subtitleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { input in
            var output = input
            output.font = UIFontMetrics(forTextStyle: .caption1).scaledFont(for: .systemFont(ofSize: 12, weight: signedOut ? .semibold : .regular), maximumPointSize: 13)
            output.foregroundColor = signedOut ? .tintColor : .secondaryLabel
            return output
        }
        if signedOut { config.subtitle = "登录" }
        config.titleAlignment = .leading
        config.titleLineBreakMode = .byTruncatingTail
        config.subtitleLineBreakMode = .byTruncatingMiddle
        config.image = icon(signedOut ? "chevron.right" : "chevron.down")?.applyingSymbolConfiguration(.init(pointSize: 10))
        config.imagePlacement = .trailing
        config.imagePadding = 6
        config.contentInsets = headingInsets
        location.configuration = config
        location.accessibilityLabel = config.title
        location.accessibilityValue = signedOut ? "未登录" : config.subtitle
        location.accessibilityHint = signedOut ? "登录 Coda 账号" : nil
        location.invalidateIntrinsicContentSize()
        // 未登录时绑定、同步和改执行端都不可用，只保留登录入口。
        location.showsMenuAsPrimaryAction = !signedOut
        guard !signedOut else {
            location.menu = nil
            return
        }
        var moves: [UIMenuElement] = []
        if root?.continuity.primaryDevice != nil, !handoffKey.isEmpty {
            let side = local ? "remote" : "local"
            moves.append(touchAction(.selection, title: local ? "改到远端继续" : "改到本机继续",
                                     image: icon(local ? "desktopcomputer" : "iphone")) { [weak self] _ in
                guard let self else { return }
                root?.moveSession(handoffKey, to: side, from: self)
            })
        }
        // 连接哪台电脑在设置和模块页里切换，设置入口在会话栏，这里只管主工作机与对话同步。
        let sync = root?.continuity
        location.menu = UIMenu(children: moves + [
            UIMenu(title: sync?.primaryDevice == nil ? "" : sync?.status ?? "", options: .displayInline, children: syncActions()),
            touchAction(title: "刷新会话", image: icon("arrow.clockwise")) { [weak self] _ in self?.reload() }
        ])
    }

    private func syncActions() -> [UIMenuElement] {
        guard let root else { return [] }
        let sync = root.continuity
        var rows: [UIMenuElement] = []
        if sync.ready {
            rows.append(touchAction(title: "立即同步全部对话", image: icon("arrow.triangle.2.circlepath")) { [weak root] _ in
                root?.continuity.refresh()
            })
        } else {
            if sync.primaryDevice != nil {
                let title = sync.bound ? "重试对话同步" : root.remote == nil ? "重新连接主工作机" : "选择主工作机连接"
                rows.append(touchAction(title: title, image: icon("arrow.clockwise")) { [weak self] _ in
                    guard let self else { return }
                    self.root?.resumePrimary(from: self)
                })
            }
            if sync.primaryDevice == nil || root.remote != nil {
                // 已连接电脑时直接绑定它，未连接时先选电脑再绑定，不再另设「选择接力电脑」。
                let name = "「" + root.computer.text("name", "电脑") + "」"
                let title = sync.bound ? "重新申请授权" : sync.primaryDevice != nil ? "改绑到" + name
                    : root.remote != nil ? "将" + name + "设为主工作机" : "绑定主工作机"
                let bind = touchAction(title: title, image: icon("desktopcomputer.and.arrow.down")) { [weak self] _ in
                    guard let self else { return }
                    self.root?.bindBot(from: self)
                }
                rows.append(bind)
            }
        }
        if sync.primaryDevice != nil {
            rows.append(touchAction(title: "解除主工作机绑定", image: icon("link.badge.minus"), attributes: .destructive) { [weak self, weak root] _ in
                guard let self, let root else { return }
                root.continuity.forget(from: self) { [weak root] in root?.pauseReconnect() }
            })
        }
        return rows
    }

    private func settings() {
        guard let root else { return }
        sheet(SettingsPage(root))
    }

    private func reload(file: String? = nil, fromSync: Bool = false) {
        let context = generation
        restoring?.cancel()
        restoring = performTask(feedbackOnError: !fromSync) { [self] in
            let state = try await api.json(.botState)
            UserDefaults.standard.set(state.flag("deviceTools"), forKey: phoneKey)
            let list = try await api.json(.botList).rows("bots")
            if fromSync && (generation != context || removing || busy || posting || importing || attachmentPicker != nil || presentedViewController != nil || field.isFirstResponder || dictation != nil) {
                syncPending = true
                return
            }
            directory = state.text("directory")
            bots = list
            guard !directory.isEmpty, let bot = list.first(where: {
                $0.text("file") == (file ?? currentFile.nilIfEmpty ?? UserDefaults.standard.string(forKey: selectionKey))
            }) ?? list.first(where: { $0.flag("isDefault") }) ?? list.first else {
                throw ServiceError("没有可打开的会话")
            }
            if fromSync && currentFile == bot.text("file") {
                current = bot
                avatar = bot.text("avatar", "codaAvatar")
                updatePrompt()
                updateLocation()
                root?.reloadSessions()
                if refreshCurrent && viewIfLoaded?.window != nil { observe() }
                refreshCurrent = false
                return
            }
            select(bot)
        }
    }

    private func select(_ bot: Record) {
        syncPending = false
        refreshCurrent = false
        restoring?.cancel()
        stopSpeech()
        if !currentFile.isEmpty { draft[currentFile] = (field.text, files) }
        liveTask?.cancel()
        generation = UUID()
        current = bot
        remoteMessages[bot.text("file")] = nil
        root?.markCurrentSession()
        updatePrompt()
        latestSequence = 0
        roomMembers = []
        posting = queued[currentFile] != nil
        field.text = draft[currentFile]?.0 ?? ""
        (attachmentPicker as? VoiceClipPage)?.discard()
        attachmentPicker = nil
        importing = false
        files = draft[currentFile]?.1 ?? []
        configureAttachments()
        UserDefaults.standard.set(currentFile, forKey: selectionKey)
        avatar = bot.text("avatar", "codaAvatar")
        hideWelcome()
        lines = []
        modelId = ""
        localEffort = ""
        showModelName()
        busy = bot.flag("running") || posting
        canWrite = false
        textViewDidChange(field)
        updateLocation()
        render()
        observe()
    }

    override func resume() {
        if currentFile.isEmpty { reload() } else if queued[currentFile] == nil { observe() }
    }

    private func observe() {
        liveTask?.cancel()
        let file = currentFile
        let token = generation
        let api = api
        let target = ClientSession(directory: directory, sessionFile: file)
        let params = ["directory": target.directory, "sessionFile": target.sessionFile]
        let connection = root?.continuity, group = room
        let signed = !group && connection?.signedChannel(for: api) == true
        let empty = lines.isEmpty
        /// `known` 是已取到的完整历史，远端会话每次只取尾部再接上。
        func snapshot(_ known: [Record]) async throws -> (Record, Bool?) {
            let channel = group ? nil : connection?.signedChannel(for: api)
            if channel == true { return (try await BotPage.remoteTail(api, file: file, known: known), true) }
            return (try await api.json(.agentGet, query: params), channel)
        }
        liveTask = Task { [weak self] in
            do {
                // 远端会话先显示宿主缓存（预取或上次打开的尾部），再取最新的。
                if signed && empty && self?.remoteKernel[file] == nil, let cached = try? await API().json(.botSessionCached, ["file": file]),
                   var preview = cached["snapshot"] as? Record, self?.generation == token, self?.lines.isEmpty == true {
                    preview["running"] = false
                    self?.applyHistory(preview)
                }
                let first = try await snapshot(self?.remoteMessages[file] ?? [])
                var session = first.0
                let channel = first.1
                guard self?.generation == token else { return }
                if session.flag("running"), let channel, self?.turnChannel[file] == nil {
                    self?.turnChannel[file] = channel
                }
                self?.applyHistory(session)
                // 第一次打开长对话时只有最后一页，再用一次请求补齐更早的历史。
                if channel == true, session.number("offset") > 0 {
                    session = try await BotPage.earlier(api, file: file, session: session)
                    guard self?.generation == token else { return }
                    self?.applyHistory(session)
                }
                if channel == true { self?.remoteMessages[file] = session.rows("messages") }
                if self?.room == true {
                    while !Task.isCancelled && self != nil {
                        var query = ["sessionFile": file]
                        if let seq = self?.latestSequence, seq > 0 { query["sinceSeq"] = String(seq) }
                        try await api.stream(.botGroupEvents, query: query) { [weak self] event in
                            guard self?.generation == token else { throw CancellationError() }
                            self?.roomEvent(event)
                        }
                        try await Task.sleep(for: .seconds(2))
                    }
                } else {
                    // 远端单聊由电脑推送变化，断线后按缺口补齐再续上。电脑版本较旧不支持时退回轮询。
                    var following = channel == true
                    var failures = 0
                    while following, self?.generation == token {
                        guard self?.viewIfLoaded?.window != nil, UIApplication.shared.applicationState == .active else {
                            // 回到前台或重新显示时再订阅。
                            if !Task.isCancelled { self?.liveTask = nil }
                            return
                        }
                        var seq = 0
                        var gap = false
                        do {
                            try await api.stream(.botRelayEvents, ["sessionFile": file]) { [weak self] event in
                                guard let self, generation == token else { throw CancellationError() }
                                seq += 1
                                guard event.number("seq") == seq, followed(event, file: file) else {
                                    gap = true
                                    throw CancellationError()
                                }
                                failures = 0
                            }
                            // 电脑没发任何一帧就结束（例如会话已删除）时同样退避，避免频繁重连。
                            if seq == 0 { failures += 1 }
                        } catch is CancellationError where gap {
                        } catch let error as ServiceError where error.status == 404 {
                            following = false
                            continue
                        } catch let error as ServiceError where [401, 403].contains(error.status) {
                            // 授权失效由接力状态提示，重新显示或回到前台时再订阅。
                            if !Task.isCancelled { self?.liveTask = nil }
                            return
                        } catch is CancellationError {
                            throw CancellationError()
                        } catch {
                            failures += 1
                        }
                        guard self?.generation == token else { return }
                        if gap {
                            // 缺少前缀或历史被改写时丢掉本地前缀，按快照重新补齐，再从电脑当前状态续上。
                            self?.remoteMessages[file] = nil
                            var latest = try await snapshot([]).0
                            if latest.number("offset") > 0 {
                                latest = try await BotPage.earlier(api, file: file, session: latest)
                            }
                            guard self?.generation == token else { return }
                            self?.remoteMessages[file] = latest.rows("messages")
                            self?.applyHistory(latest)
                        } else {
                            // 回复进行中尽快续上，免得电脑已经结束而手机还停在「正在思考」。
                            let longest = self?.busy == true ? 3 : 30
                            try await Task.sleep(for: .seconds(min(longest, 1 << min(failures, 5))))
                        }
                    }
                    if following { return }
                    while self?.busy == true && self?.queued[file] == nil {
                        try await Task.sleep(for: .seconds(2))
                        let next = try await snapshot(self?.remoteMessages[file] ?? [])
                        var latest = next.0
                        let route = next.1
                        guard self?.generation == token else { return }
                        if route == true, latest.number("offset") > 0 {
                            latest = try await BotPage.earlier(api, file: file, session: latest)
                            guard self?.generation == token else { return }
                        }
                        if latest.flag("running"), let route, self?.turnChannel[file] == nil {
                            self?.turnChannel[file] = route
                        }
                        if route == true { self?.remoteMessages[file] = latest.rows("messages") }
                        self?.applyHistory(latest)
                    }
                }
            } catch is CancellationError {
            } catch {
                if self?.generation == token { self?.setStatus(error.localizedDescription) }
            }
        }
    }

    /// 把观看流的一帧接到已取到的完整历史上并显示。缺少前缀时返回 false，由调用方重新补齐。
    private func followed(_ event: Record, file: String) -> Bool {
        guard file == currentFile, queued[file] == nil else { return true }
        let known = remoteMessages[file] ?? []
        var session = event.object("session")
        let rows = session.rows("messages")
        switch event.text("type") {
        case "session":
            let offset = event.number("offset")
            guard offset == 0 || (!event.flag("reset") && BotPage.continues(known, at: offset, anchor: event.text("anchor"))) else {
                return false
            }
            session["messages"] = Array(known.prefix(offset)) + rows
        case "sessionDelta":
            let preserve = event.number("preserve")
            guard known.count >= preserve else { return false }
            session["messages"] = Array(known.prefix(preserve)) + rows
        default:
            return true
        }
        session["offset"] = 0
        remoteMessages[file] = session.rows("messages")
        if session.flag("running"), turnChannel[file] == nil { turnChannel[file] = true }
        applyHistory(session)
        return true
    }

    /// 远端单聊只取最后 40 条。已取到的完整历史够长时按序号接上，否则留给 `earlier` 补齐。
    private static func remoteTail(_ api: API, file: String, known: [Record]) async throws -> Record {
        var session = try await api.json(.botRelaySnapshot, ["sessionFile": file, "tail": 40])
        let offset = session.number("offset")
        if offset > 0 && continues(known, at: offset, anchor: session.text("anchor")) {
            session["messages"] = Array(known.prefix(offset)) + session.rows("messages")
            session["offset"] = 0
        }
        return session
    }

    /// 已取到的历史够长，且 `offset` 前一条与电脑给的标识相同，才能直接接上。电脑没给标识时只比长度。
    private static func continues(_ known: [Record], at offset: Int, anchor: String) -> Bool {
        guard known.count >= offset else { return false }
        return anchor.isEmpty || known[offset - 1].text("id") == anchor
    }

    /// 补齐 `offset` 之前的全部历史，单页上限 5000 条。
    private static func earlier(_ api: API, file: String, session: Record) async throws -> Record {
        var older: [Record] = []
        var end = session.number("offset")
        while end > 0 {
            let page = try await api.json(.botRelaySnapshot, ["sessionFile": file, "tail": min(end, 5000), "before": end])
            let start = page.number("offset")
            let rows = page.rows("messages")
            guard !rows.isEmpty, start < end else { break }
            older = rows + older
            end = start
        }
        var full = session
        full["messages"] = older + session.rows("messages")
        full["offset"] = end
        return full
    }

    private func updatePrompt() {
        let prompt = "给 \(current.text("name", "Coda")) 发消息"
        field.accessibilityLabel = prompt
        placeholder.text = traitCollection.preferredContentSizeCategory.isAccessibilityCategory ? "消息" : prompt
    }

    private func hideWelcome() {
        welcome?.removeFromSuperview()
        table.isHidden = false
    }

    override func render(_ toBottom: Bool = false) {
        if !lines.isEmpty && welcome != nil { hideWelcome() }
        super.render(toBottom)
    }

    private func showWelcome() {
        hideWelcome()
        let token = generation
        let page = Welcome(bot: current, portraits: portraits) { [weak self] prompt in
            guard let self, token == generation, canWrite, !busy, !posting, dictation == nil else { return }
            TouchFeedback.play(.tap)
            field.becomeFirstResponder()
            let text = (field.text ?? "") as NSString
            let range = field.selectedRange
            if range.location <= text.length, NSMaxRange(range) <= text.length {
                let before = text.substring(to: range.location).last
                let after = text.substring(from: NSMaxRange(range)).first
                field.insertText((before?.isWhitespace == false ? "\n" : "") + prompt
                                 + (after?.isWhitespace == false ? "\n" : ""))
            } else { field.insertText(prompt) }
            textViewDidChange(field)
        }
        // 空表的背景既会被滚动手势拦截，也不会进入 VoiceOver 的单元格列表。
        table.isHidden = true
        page.translatesAutoresizingMaskIntoConstraints = false
        view.insertSubview(page, aboveSubview: table)
        NSLayoutConstraint.activate([
            page.leadingAnchor.constraint(equalTo: clearArea.leadingAnchor), page.trailingAnchor.constraint(equalTo: clearArea.trailingAnchor),
            page.topAnchor.constraint(equalTo: clearArea.topAnchor), page.bottomAnchor.constraint(equalTo: clearArea.bottomAnchor)
        ])
        welcome = page
    }

    private func applyHistory(_ session: Record) {
        let initial = lines.isEmpty
        if api.device != nil, !room, !writingKernel, !changingModel {
            let kernelChanged = session.text("kernel").nilIfEmpty.map { $0 != remoteKernel[currentFile] } ?? false
            if let id = session.text("kernel").nilIfEmpty { setRemoteKernel(id, for: currentFile) }
            if let model = session.text("kernelModel").nilIfEmpty { inheritedModel[currentFile] = model }
            if kernelChanged { updateLocation() }
            else if native { showModelName() }
        }
        let history = session.rows("messages")
        lines = Line.history(history, portraits: portraits?.byMember ?? [:])
        latestSequence = history.map { $0.object("groupMessage").number("seq") }.max() ?? 0
        if lines.isEmpty { showWelcome() }
        if api.device != nil, let id = session.text("modelId").nilIfEmpty {
            if id.hasPrefix("custom:") { hasDesktopModel.insert(currentFile) } else { hasDesktopModel.remove(currentFile) }
        }
        if !room, !changingModel, let id = session.text("modelId").nilIfEmpty, !(api.device != nil && id.hasPrefix("custom:")) {
            modelId = id
            showModelName()
        }
        busy = session.flag("running") || queued[currentFile] != nil
        if !busy { turnChannel[currentFile] = nil }
        if busy, let card = lines.last(where: { $0.question != nil })?.question {
            showPending(card)
        } else if busy && lines.last?.role == "assistant" {
            setStatus("正在回复…", .writing)
        } else { setStatus(busy ? "正在思考…" : "") }
        canWrite = true
        render(initial)
    }

    override func questionRestriction(_ card: Record) -> String? {
        if let restriction = super.questionRestriction(card) { return restriction }
        guard room, let origin = card.text("origin").nilIfEmpty else { return nil }
        return origin == (api.device == nil ? "local" : "relay") ? nil : "请在发起群聊的设备上处理"
    }

    private func roomEvent(_ e: Record) {
        func appendMessage(_ row: Record) {
            let meta = row.object("groupMessage")
            let seq = meta.number("seq")
            if seq > 0 && seq <= latestSequence { return }
            let segment = meta.text("segmentId")
            if !segment.isEmpty { lines.removeAll { $0.id == segment } }
            latestSequence = max(seq, latestSequence)
            lines += Line.history([row], portraits: portraits?.byMember ?? [:])
        }
        switch e.text("type") {
        case "roomSync", "memberStates":
            e.rows("messages").forEach(appendMessage)
            roomMembers = e.rows("members")
            let active = roomMembers.filter { $0.text("phase") != "idle" }
            busy = !active.isEmpty
            // roomSync 带完整待答列表，成员状态增量则不带卡片。
            if let pending = e["pendingCards"] as? [Record] {
                lines.removeAll { $0.question != nil }
                lines += pending.filter { !$0.flag("answered") }.map(Line.prompt)
            }
            if let pending = lines.last(where: { $0.question != nil })?.question {
                showPending(pending)
            } else { setStatus(active.isEmpty ? "" : active.map { $0.text("name") }.joined(separator: "、") + " 正在回复", .thinking) }
        case "roomMessage": appendMessage(e.object("message"))
        case "memberStreamStart":
            let member = bots.first { $0.text("file") == e.text("memberFile") }
            lines.append(Line("", name: e.text("memberName"), id: e.text("segmentId"),
                              note: e.object("replyTo").text("preview"), reference: e.object("replyTo").text("id"),
                              avatar: member?.text("avatar")))
        case "memberStreamDelta":
            increment(["type": "text", "blockId": e.text("segmentId"), "delta": e.text("delta")])
            return
        case "groupCascadeInterrupted": setStatus("连续回复已达上限")
        case "allSkipped": setStatus("无人发言 · 可 @ 成员")
        case "roomMessagesDeleted": observe(); return
        case "question", "questionSettled": increment(e); return
        default: return
        }
        render()
    }

    func openSession(_ destination: SessionDestination) {
        guard (try? api.validate()) != nil else { return }
        switch destination {
        case .create: create()
        case .settings: settings()
        case .conversation(let file), .remote(let file): open(file: file)
        }
    }

    /// 会话栏点卡片直达。远端会话沿用一览带来的卡片、内核和会话目录，不等完整列表；
    /// 选中后再在后台补齐列表，供群聊成员和头像使用。
    func open(file: String, card: Record? = nil, directory folder: String? = nil) {
        loadViewIfNeeded()
        guard (try? api.validate()) != nil else { return }
        if let card, api.device != nil {
            if !writingKernel, !changingModel, let kernel = card.text("kernel").nilIfEmpty, kernel != remoteKernel[file] {
                setRemoteKernel(kernel, for: file)
                if file == currentFile { updateLocation() }
            }
            if let folder, !folder.isEmpty { directory = folder }
        }
        if file == currentFile {
            if card != nil { observe() }
            return
        }
        if let bot = bots.first(where: { $0.text("file") == file }) {
            select(bot)
        } else if var bot = card, !directory.isEmpty {
            ["key", "side", "localFile", "remoteFile", "offline", "kernel"].forEach { bot.removeValue(forKey: $0) }
            bots.append(bot)
            select(bot)
            reload(file: file, fromSync: true)
        } else {
            reload(file: file)
        }
    }

    private func create() {
        let alert = UIAlertController(title: "新建", message: nil, preferredStyle: .actionSheet)
        alert.popoverPresentationController?.barButtonItem = navigationItem.rightBarButtonItems?.first
        alert.addAction(dialogAction(title: "新建角色", style: .default) { [weak self] _ in self?.newBot([]) })
        alert.addAction(dialogAction(title: "新建群聊", style: .default) { [weak self] _ in self?.members([]) })
        alert.addAction(dialogAction(title: "取消", style: .cancel))
        present(alert, animated: true)
    }

    private func newBot(_ members: [String]) {
        ask(members.isEmpty ? "角色名称" : "群聊名称", button: "新建") { [weak self] name in
            guard let self else { return }
            performTask {
                var input: Record = ["name": name]
                if !members.isEmpty { input["members"] = members }
                if !self.modelId.isEmpty && members.isEmpty { input["modelId"] = self.modelId }
                let bot = try await self.api.json(.botCreate, input)
                TouchFeedback.play(.success, from: self)
                self.reload(file: bot.text("file"))
            }
        }
    }

    private func members(_ selected: [String]) {
        let choices = bots.filter { $0["members"] == nil && !selected.contains($0.text("file")) }
            .map { Item($0.text("name"), id: $0.text("file")) }
        let creating = selected.isEmpty
        if creating && choices.count < 2 { showError(ServiceError("至少需要两个角色")); return }
        guard selected.count < 12 else { showError(ServiceError("群聊成员已达上限")); return }
        guard !choices.isEmpty else { showError(ServiceError("所有角色都已在群聊中")); return }
        let file = currentFile
        choose(creating ? "选择群聊成员" : "添加群聊成员", rows: choices, multiple: true) { [weak self] added in
            guard let self, !added.isEmpty else { return }
            let ids = selected + added
            guard (2...12).contains(ids.count) else { showError(ServiceError("请选 2–12 位成员")); return }
            if creating { newBot(ids) }
            else {
                performTask {
                    _ = try await self.api.json(.botMembersSave, ["file": file, "members": added])
                    TouchFeedback.play(.success, from: self)
                    self.reload(file: file)
                }
            }
        }
    }

    private func options() {
        guard !currentFile.isEmpty else { return }
        let file = currentFile
        let alert = UIAlertController(title: current.text("name"), message: nil, preferredStyle: .actionSheet)
        alert.popoverPresentationController?.barButtonItem = navigationItem.rightBarButtonItems?.last
        func add(_ name: String, _ action: @escaping () -> Void) {
            alert.addAction(dialogAction(title: name, style: .default) { _ in action() })
        }
        if !lines.isEmpty {
            let context = generation
            add("查找对话") { [weak self] in
                guard let self, context == generation, currentFile == file else { return }
                findInConversation(room: room)
            }
        }
        add("重命名") { [self] in
            ask("新名称", value: current.text("name")) { name in
                self.performTask {
                    _ = try await self.api.json(.agentRename, [
                        "directory": self.directory, "sessionFile": file, "name": name
                    ])
                    TouchFeedback.play(.success, from: self)
                    self.reload(file: file)
                }
            }
        }
        if room {
            add("添加成员") { [self] in members(current["members"] as? [String] ?? []) }
        } else {
            add("角色人设") { [self] in
                sheet(TextPage("角色人设", text: current.text("persona")) { [self] value in
                    var input: Record = ["file": file, "action": value.trimmed.isEmpty ? "reset" : "set"]
                    input["persona"] = value.trimmed.nilIfEmpty
                    _ = try await api.json(.botPersonaSave, input)
                    reload(file: file)
                })
            }
            add("角色记忆") { [self] in
                performTask { [self] in
                    let view = try await api.json(.botMemoryRead, query: ["file": file])
                    let archive = view.text("content")
                    guard let split = archive.range(of: "\n---\n"), archive.hasPrefix("---\n") else {
                        throw ServiceError("记忆格式不兼容，无法编辑")
                    }
                    let visible = String(archive[split.upperBound...]).trimmed
                    let metadata = String(archive[..<split.upperBound])
                    sheet(TextPage("角色记忆", text: visible) { [api] value in
                        _ = try await api.json(.botMemoryWrite, ["file": file, "content": metadata + "\n" + value + "\n",
                                                                  "revision": view.text("revision")])
                    })
                }
            }
        }
        if !current.flag("isDefault") && canHandoff && canWrite {
            let token = generation
            alert.addAction(dialogAction(title: room ? "删除群聊" : "删除角色", style: .destructive) { [weak self] _ in
                guard let self, token == generation, currentFile == file else { return }
                prepareRemoval(file: file, token: token)
            })
        }
        alert.addAction(dialogAction(title: "取消", style: .cancel))
        present(alert, animated: true)
    }

    private var removalNotice: String {
        "已绑定设备会同步删除。"
    }

    private func canRemove(file: String, token: UUID) -> Bool {
        currentFile == file && token == generation && canWrite && !removing && !busy &&
        !posting && !importing && dictation == nil && queued[file] == nil
    }

    override func removalAction(for line: Line) -> (() -> Void)? {
        let token = generation, file = currentFile
        guard let target = line.removal, canRemove(file: file, token: token) else { return nil }
        return { [weak self] in
            guard let self, presentedViewController == nil, viewIfLoaded?.window != nil,
                  canRemove(file: file, token: token), lines.contains(where: { $0.removal == target }) else { return }
            TouchFeedback.play(.tap)
            var body: Record = ["directory": directory, "sessionFile": file]
            let hint: String
            switch target {
            case .entry(let id):
                body["entryIds"] = [id]
                hint = ""
            case .reply(let id):
                body["replyTo"] = id
                hint = "保留你的提问。"
            }
            confirm(hint.isEmpty ? "删除这条消息？" : "删除这条回复？", hint + removalNotice, button: "删除", destructive: true) { [weak self] in
                guard let self, canRemove(file: file, token: token), lines.contains(where: { $0.removal == target }) else { return }
                performTask { [weak self] in
                    try await self?.removeMessage(body, target: target, file: file, token: token)
                }
            }
        }
    }

    private func removeMessage(_ body: Record, target: Line.Removal, file: String, token: UUID) async throws {
        guard canRemove(file: file, token: token), lines.contains(where: { $0.removal == target }) else { return }
        removing = true
        updateActions()
        defer { removing = false; updateActions() }
        let session = try await api.json(.agentMessage, body)
        root?.continuity.afterTurn()
        guard token == generation, file == currentFile else { return }
        TouchFeedback.play(.success, from: self)
        liveTask?.cancel()
        remoteMessages[file] = nil
        applyHistory(session)
        root?.reloadSessions()
        observe()
    }

    private func prepareRemoval(file: String, token: UUID) {
        performTask { [self] in
            guard canRemove(file: file, token: token), !current.flag("isDefault") else { return }
            let list = try await api.json(.botList).rows("bots")
            guard let selected = list.first(where: { $0.text("file") == file }), !selected.flag("isDefault"),
                  !selected.flag("running"), canRemove(file: file, token: token) else { return }
            let preview = try await api.json(.botRemovePreview, query: ["file": file])
            let data = try JSONSerialization.data(withJSONObject: preview.rows("revisions"))
            let versions = try JSONDecoder().decode([ClientBotRevision].self, from: data)
            guard let version = versions.first(where: { $0.file == file }), !version.revision.isEmpty else {
                throw ServiceError("无法确认会话版本，请更新执行端后重试")
            }
            guard canRemove(file: file, token: token) else { return }
            let memories = preview.rows("memories").filter { $0.text("botFile") == file && !$0.text("id").isEmpty }
            let skills = preview.rows("skills").filter { $0.text("botFile") == file && !$0.text("slug").isEmpty }
            let rows = memories.map { Item($0.text("content"), $0.text("why"), symbol: "brain", id: "memory." + $0.text("id")) }
                + skills.map { Item($0.text("name"), $0.text("description"), symbol: "wand.and.stars", id: "skill." + $0.text("slug")) }
            if rows.isEmpty {
                confirmRemoval(selected, revision: version.revision, token: token, retain: [])
            } else {
                choose("保留到全局的记忆与技能", rows: rows, multiple: true, selected: rows.map(\.id)) { [weak self] selection in
                    self?.confirmRemoval(selected, revision: version.revision, token: token, retain: selection)
                }
            }
        }
    }

    private func confirmRemoval(_ bot: Record, revision: String, token: UUID, retain: [String]) {
        let file = bot.text("file")
        guard canRemove(file: file, token: token), !current.flag("isDefault") else { return }
        let name = bot.text("name")
        let retention = retain.isEmpty ? "" : "已选 \(retain.count) 项保留到全局。"
        let detail = room ? "群聊记录与定时任务会删除，成员保留。" : "对话、专属目录、定时任务与私有记忆会删除。"
        confirm("删除「\(name)」？", detail + retention + removalNotice, button: "删除", destructive: true) { [weak self] in
            guard let self, canRemove(file: file, token: token), !current.flag("isDefault") else { return }
            performTask { [weak self] in
                try await self?.removeRole(bot, file: file, revision: revision, token: token, retain: retain)
            }
        }
    }

    private func removeRole(_ bot: Record, file: String, revision: String, token: UUID, retain: [String]) async throws {
        let name = bot.text("name")
        guard canRemove(file: file, token: token) else { return }
        removing = true
        updateActions()
        defer { removing = false; updateActions() }
        let list = try await api.json(.botList).rows("bots")
        guard token == generation && file == currentFile else { return }
        guard let latest = list.first(where: { $0.text("file") == file }), !latest.flag("running"),
              !latest.flag("isDefault"), latest.text("modified") == bot.text("modified"),
              latest.text("name") == name else { throw ServiceError("对话已更新，请重新核对后删除") }
        _ = try await api.json(.botRemove, [
            "file": file, "expectedRevision": revision,
            "retainMemoryIds": retain.filter { $0.hasPrefix("memory.") }.map { String($0.dropFirst(7)) },
            "retainSkills": retain.filter { $0.hasPrefix("skill.") }.map { String($0.dropFirst(6)) }
        ])
        draft.removeValue(forKey: file)
        nativeMenu = nativeMenu.filter { !$0.key.hasPrefix("botLocalKernel." + (api.device ?? "") + "." + file + ".") }
        root?.continuity.afterTurn()
        setRemoteKernel(nil, for: file)
        remoteMessages[file] = nil
        guard token == generation && file == currentFile else { root?.reloadSessions(); return }
        TouchFeedback.play(.success, from: self)
        generation = UUID()
        current = [:]
        canWrite = false
        liveTask?.cancel()
        field.text = ""
        files.removeAll()
        configureAttachments()
        hideWelcome()
        lines = []
        render()
        reload()
    }

    override var conversationContext: String { generation.uuidString }
    override var modelContext: String { conversationContext + menuKey + selectionRevision.uuidString }
    override var selectedModelId: String { kernel == "codex" ? "" : modelId }

    override func modelActions() async throws -> [UIMenuElement] {
        if !room && api.device == nil { return try await localModelActions() }
        guard room else { return try await super.modelActions() }
        let members = current["members"] as? [String] ?? []
        let token = generation
        return bots.filter { members.contains($0.text("file")) }.map { member in
            let name = member.text("name")
            return UIAction(title: name, image: icon("at")) { [weak self] _ in
                guard let self, generation == token, canWrite else { return }
                TouchFeedback.play(.selection)
                field.insertText("@\(name) ")
                field.becomeFirstResponder()
            }
        }
    }

    private func localModelActions() async throws -> [UIMenuElement] {
        let context = modelContext
        let models = try await api.models()
        guard context == modelContext, canWrite, !busy else { return [] }
        guard !models.isEmpty else { throw ServiceError("暂无可用模型，请先登录或添加供应商") }
        catalog = models
        fitLocalEffort()
        var menu: [UIMenuElement] = []
        let levels = modelId.isEmpty ? [] : HarnessEffort.levels(models.first { $0.modelId == modelId }?.reasoningLevels)
        if !levels.isEmpty {
            menu.append(UIMenu(title: "思考强度", subtitle: HarnessEffort.label(localEffort), image: icon("brain"),
                               options: .singleSelection,
                               children: ([""] + levels).map { level in
                                   touchAction(.selection, title: HarnessEffort.label(level),
                                               state: level == localEffort ? .on : .off) { [weak self] _ in
                                       guard let self, context == modelContext, canWrite, !busy else { return }
                                       localEffort = level
                                       showModelName()
                                   }
                               }))
        }
        menu += try modelChoices(models)
        return menu
    }

    private func fitLocalEffort() {
        let levels = HarnessEffort.levels(catalog.first { $0.modelId == modelId }?.reasoningLevels)
        if !localEffort.isEmpty && !levels.contains(localEffort) { localEffort = "" }
    }

    override func selectModel(_ id: String) async throws {
        guard !writingKernel, catalog.contains(where: { $0.modelId == id }) else { return }
        let file = currentFile, context = modelContext
        let bridge = kernel == "codex"
        if bridge && root?.continuity.signedChannel(for: api) != true { throw ServiceError("主工作机未连接") }
        _ = try await api.json(.botModelSave, ["file": file, "modelId": id])
        guard modelContext == context else { return }
        modelId = id
        fitLocalEffort()
        if bridge {
            do { try await switchKernel("codexCoda") }
            catch is CancellationError { return }
            catch {
                guard modelContext == context else { return }
                throw ServiceError("Coda 模型已保存，未能确认 Codex 通道切换。\(error.localizedDescription)")
            }
        }
        showModelName()
    }

    /// 电脑上的会话正用着只有那台电脑能用的自定义模型，不能悄悄换成账号模型。
    private var hasDesktopModel: Set<String> = []
    private var recentModelKey: String { selectionKey + ".recentModel" }

    /// 会话还没选过模型时，沿用切换执行端前的模型或这台设备最近用的模型。都不可用才打开模型菜单，草稿保留。
    private func chooseModelThenSubmit() {
        let wanted = [carriedModel[currentFile], UserDefaults.standard.string(forKey: recentModelKey)].compactMap { $0?.nilIfEmpty }
        guard !wanted.isEmpty, !hasDesktopModel.contains(currentFile) else { pickModel(); return }
        let context = modelContext
        changingModel = true
        updateActions()
        performTask { [weak self] in
            guard let self else { return }
            var chosen = false, missing = false
            defer {
                changingModel = false
                updateActions()
                if context == modelContext { if chosen { submit() } else if missing { pickModel() } }
            }
            let models = try await api.models()
            guard context == modelContext, canWrite, !busy else { return }
            guard let id = wanted.first(where: { id in models.contains { $0.modelId == id } }) else {
                missing = true
                return
            }
            catalog = models
            try await selectModel(id)
            chosen = !modelId.isEmpty
        }
    }

    override func submit() {
        guard !writingKernel, !changingModel, hasInput, !currentFile.isEmpty, attachmentPicker == nil else { return }
        let selected = kernel
        let menu = native ? nativeMenu[menuKey] : nil
        let catalogKey = menuKey
        guard let signed = room || api.device == nil ? false : root?.continuity.signedChannel(for: api) else {
            root?.continuity.refresh()
            showError(ServiceError("主工作机连接中，稍后再发"))
            return
        }
        if selected != "codacli" && !signed {
            root?.bindBot(from: self)
            return
        }
        if modelId.isEmpty && !room && (selected == "codacli" || selected == "codexCoda") { chooseModelThenSubmit(); return }
        if !modelId.isEmpty && !room { UserDefaults.standard.set(modelId, forKey: recentModelKey) }
        if selected != "codacli" {
            let mib = 1024 * 1024
            guard files.reduce(0, { $0 + $1.data.count }) <= attachmentBudget else { showError(ServiceError("附件合计超过 20 MiB")); return }
            for file in files {
                let audio = file.mime.hasPrefix("audio/")
                if file.mime.hasPrefix("video/") || (audio && (selected == "codexCoda" || menu?.selected?.audio == false))
                    || (file.mime.hasPrefix("image/") && menu?.selected?.image == false) {
                    showError(ServiceError("当前内核不支持此类附件"))
                    return
                }
                let limit = audio ? (selected == "agy" ? 16 : 12) : file.mime.hasPrefix("image/") ? 16 : 10
                guard file.data.count <= limit * mib else { showError(ServiceError("\(file.name) 超过 \(limit) MiB 上限")); return }
            }
        }
        let file = currentFile, token = generation, message = field.text.trimmed
        let localFiles = files, group = room, model = modelId, effort = localEffort
        let requestId = UUID().uuidString.lowercased()
        // 关闭「使用位置」后仍要声明：历史里有过调用时撤掉工具，模型会把调用写成正文。由手机拒绝读取。
        let phoneQueries = asksPhone
        let origin = api
        let dir = directory
        TouchFeedback.play(.press)
        let delivery = Delivery(signed: signed)
        if !group { sending[file] = delivery }
        posting = true
        if !group {
            liveTask?.cancel()
            beginBackground()
            busy = true
        }
        setStatus(localFiles.isEmpty ? "正在发送…" : "正在上传附件…")
        field.text = ""
        files.removeAll()
        configureAttachments()
        textViewDidChange(field)
        if !group {
            if !message.isEmpty { lines.append(Line(message, role: "user", id: requestId)) }
            lines += localFiles.map { var row = Line($0.name, role: "file"); row.mine = true; return row }
            render(true)
        }
        queued[file] = Task { [weak self] in
            var accepted = false
            var completed = false
            var problem: Error?
            defer {
                self?.queued[file] = nil
                self?.sending[file] = nil
                if completed { self?.turnChannel[file] = nil }
                if accepted { self?.root?.continuity.afterTurn() }
                if !group { self?.endBackground() }
                if self?.currentFile == file {
                    self?.posting = false
                    self?.updateActions()
                    if !group {
                        self?.busy = false
                        self?.observe()
                    } else if problem == nil { self?.setStatus("") }
                }
                if delivery.stopped && !accepted && problem == nil { problem = CancellationError() }
                if let problem, !(problem is CancellationError) || delivery.stopped {
                    if !accepted {
                        if self?.currentFile == file {
                            if let text = self?.field.text { self?.field.text = message + (text.isEmpty ? "" : "\n" + text) }
                            self?.files.insert(contentsOf: localFiles, at: 0)
                            self?.configureAttachments()
                            self?.updateActions()
                        } else {
                            let old = self?.draft[file] ?? ("", [])
                            self?.draft[file] = (message + old.0, localFiles + old.1)
                        }
                    }
                    if !(problem is CancellationError) { self?.showError(problem) }
                }
            }
            do {
                let attachments = try await origin.upload(localFiles, directory: dir)
                try origin.validate()
                guard !delivery.stopped else { throw CancellationError() }
                if !group, origin.device != nil, self?.root?.continuity.signedChannel(for: origin) != signed {
                    throw ServiceError("连接已变化，草稿已保留")
                }
                var body: Record = ["sessionFile": file, "prompt": message, "clientRequestId": requestId]
                if !attachments.isEmpty { body["attachments"] = attachments }
                if group {
                    _ = try await origin.json(.botGroupSend, body)
                    accepted = true
                } else {
                    if !model.isEmpty && (origin.device == nil || !model.hasPrefix("custom:")) { body["modelId"] = model }
                    if origin.device == nil, !effort.isEmpty { body["thinkingLevel"] = effort }
                    if selected != "codacli" { body["localKernel"] = selected }
                    else if phoneQueries { body["deviceTools"] = true }
                    if let menu, !menu.model.isEmpty {
                        body["kernelModel"] = menu.model
                        if !menu.effort.isEmpty { body["kernelEffort"] = menu.effort }
                    }
                    let endpoint: Endpoint = signed ? .botRelayTurn : .bot
                    delivery.phase = .opening
                    self?.turnChannel[file] = signed
                    try await origin.stream(endpoint, body, onOpen: { [weak self] in
                        // 回合已在宿主登记。若在打开连接期间点击过停止，现在才能可靠地送达。
                        delivery.phase = .running
                        if delivery.stopped {
                            do {
                                _ = try await origin.json(endpoint, ["sessionFile": file, "stop": true])
                            } catch {
                                // 停止失败与初次发送互相独立。继续读原流的接受回执，不能据此把已发送消息退回草稿。
                                if self?.generation == token && !Task.isCancelled {
                                    self?.showError(ServiceError("停止未生效，回复仍在继续"))
                                }
                            }
                        }
                    }) { [weak self] frame in
                        if frame.text("type") == "kernelCatalog" {
                            if let self, generation == token, menuKey == catalogKey, native,
                               let data = try? JSONSerialization.data(withJSONObject: frame),
                               let catalog = try? JSONDecoder().decode(ClientKernelCatalog.self, from: data),
                               selected == catalog.kernel {
                                nativeMenu[catalogKey] = NativeMenu(catalog: catalog, model: catalog.model ?? "", effort: catalog.effort ?? "", loadedAt: Date())
                                showModelName()
                                configureAttachmentMenu()
                            }
                            return
                        }
                        if frame.text("type") == "deviceCall" {
                            PhoneQuery.answer(frame, api: origin, signed: signed)
                            return
                        }
                        if ["accepted", "userMessage"].contains(frame.text("type")) { accepted = true }
                        if frame.text("type") == "done" { completed = true }
                        if frame.text("type") == "error" {
                            problem = ServiceError(frame.text("message", "本轮未完成") + (frame.flag("noCharge") ? "（本次未扣费）" : ""))
                        }
                        if self?.generation == token {
                            if frame.text("type") == "accepted" { self?.setStatus("正在思考…", .thinking) }
                            self?.increment(frame, kernel: selected)
                        }
                    }
                    if !completed && problem == nil { throw ServiceError("回复中断，已刷新会话") }
                }
            } catch { problem = error }
        }
    }

    override func stopTurn() {
        let file = currentFile, token = generation
        let delivery = sending[file]
        delivery?.stopped = true
        if let delivery, delivery.phase != .running {
            setStatus("正在停止…")
            if delivery.phase == .uploading { queued[file]?.cancel() }
            return
        }
        // 已发起的回合固定使用原连接和发送通道，暂时同步失败不能降级为普通请求。
        let route = delivery?.signed ?? turnChannel[file] ?? root?.continuity.signedChannel(for: api)
        if !room && api.device != nil && route == nil {
            showError(ServiceError("主工作机未连接"))
            return
        }
        let signed = route == true
        func stop(_ member: String?) {
            performTask { [self] in
                guard file == currentFile && token == generation else { return }
                var input: Record = ["sessionFile": file]
                if room {
                    input["memberFile"] = member
                    _ = try await api.json(.botGroupStop, input)
                } else {
                    input["stop"] = true
                    _ = try await api.json(signed ? .botRelayTurn : .bot, input)
                }
            }
        }
        if room {
            let active = roomMembers.filter { $0.text("phase") != "idle" }
            choose("停止回复", rows: [Item("全群停止", id: "all")] + active.map { Item($0.text("name"), id: $0.text("memberFile")) }) {
                stop($0.first == "all" ? nil : $0.first)
            }
        } else { stop(nil) }
    }

    override func answer(_ q: Record, _ input: Record) async throws {
        var body = input
        body["directory"] = directory
        body["callId"] = q.text("callId")
        _ = try await api.json(q.flag("signedBot") ? .botRelayAnswer : .agentAnswer, body)
        if queued[currentFile] == nil && !room { observe() }
    }

    override func updateActions() {
        super.updateActions()
        // 回复结束时，原有文字行可能没有重绘。同步更新长按和辅助功能入口。
        let context = canRemove(file: currentFile, token: generation) ? generation : nil
        if context != removalContext {
            removalContext = context
            refreshMessageActions()
        }
        if writingKernel { send.isEnabled = false }
        if removing {
            field.isEditable = false
            send.isEnabled = false
        }
        modelButton.isEnabled = modelButton.isEnabled && !removing && !posting && !importing && dictation == nil
        paperclip?.isEnabled = canWrite && !removing && !posting && !importing && dictation == nil && files.count < Attachment.countLimit
        field.accessibilityHint = field.text.isEmpty ? "长按可语音输入" : nil
    }

    func recordClip() {
        guard api.device != nil, !room, supportsAudio, paperclip.isEnabled, dictation == nil else { return }
        field.resignFirstResponder()
        let context = generation, key = menuKey
        let page = VoiceClipPage()
        page.modalPresentationStyle = .pageSheet
        if let sheet = page.sheetPresentationController {
            sheet.detents = traitCollection.preferredContentSizeCategory.isAccessibilityCategory ? [.large()] : [.medium(), .large()]
            sheet.prefersGrabberVisible = true
            sheet.prefersScrollingExpandsWhenScrolledToEdge = true
        }
        page.accept = { [weak self] picker, clip in
            guard let self, context == generation, key == menuKey, canWrite, supportsAudio,
                  attachmentPicker === picker, !posting, !removing, !importing, dictation == nil else {
                throw ServiceError("对话已变化，请重试")
            }
            guard files.count < Attachment.countLimit,
                  files.reduce(clip.data.count, { $0 + $1.data.count }) <= attachmentBudget else {
                throw ServiceError("最多 \(Attachment.countLimit) 个附件，合计 \(attachmentBudget / 1024 / 1024) MiB")
            }
            files.append(clip)
            configureAttachments()
            updateActions()
        }
        presentAttachmentPicker(page)
    }

    func presentAttachmentPicker(_ picker: UIViewController) {
        guard paperclip.isEnabled, presentedViewController == nil, attachmentPicker == nil else { return }
        attachmentPicker = picker
        present(picker, animated: true)
    }

    private func withAttachmentContext(_ action: @escaping @MainActor (UUID) async throws -> Void) {
        let token = generation
        performTask { [weak self] in
            guard self?.generation == token else { return }
            do { try await action(token) }
            catch {
                if self?.generation == token { throw error }
            }
        }
    }

    func importAttachments<Selection>(from picker: UIViewController, items: [Selection],
                                      load: @escaping (Selection) async throws -> Attachment) {
        guard attachmentPicker === picker else { return }
        attachmentPicker = nil
        guard !items.isEmpty, !importing, !posting else { return }
        guard files.count + items.count <= Attachment.countLimit else {
            showError(ServiceError("最多 \(Attachment.countLimit) 个附件"))
            return
        }
        importing = true
        updateActions()
        withAttachmentContext { [self] token in
            defer {
                if token == generation {
                    importing = false
                    configureAttachments()
                    updateActions()
                }
            }
            // 选中的一批按原顺序加入。读取失败或会话已切换时，不改动已有草稿。
            var batch: [Attachment] = []
            var bytes = 0
            for selection in items {
                guard token == generation else { return }
                let file = try await load(selection)
                guard token == generation else { return }
                bytes += file.data.count
                guard files.count + items.count <= Attachment.countLimit,
                      files.reduce(bytes, { $0 + $1.data.count }) <= Attachment.byteLimit else {
                    throw ServiceError("最多 \(Attachment.countLimit) 个附件，合计 60 MB")
                }
                batch.append(file)
            }
            files.append(contentsOf: batch)
            TouchFeedback.play(.selection, from: self)
        }
    }

    private var attachmentBudget: Int {
        kernel == "codacli" ? Attachment.byteLimit : 20 * 1024 * 1024
    }

    /// 所选模型能调用工具。不能时文档只能取出文字发送。
    var callsTools: Bool {
        catalog.first { $0.modelId == modelId }?.toolCalls != false
    }

    private var supportsAudio: Bool {
        kernel != "codexCoda" && (!native || nativeMenu[menuKey]?.selected?.audio != false)
    }

    private func configureAttachmentMenu() {
        let remaining = max(0, Attachment.countLimit - files.count)
        paperclip?.menu = attachmentMenu(remaining: remaining, computer: api.device != nil && !room, documents: !room && (api.device != nil || callsTools), audio: supportsAudio)
    }

    private func configureAttachments() {
        configureAttachmentMenu()
        paperclip.accessibilityValue = "\(files.count) 个附件"
        attachmentStrip.display(files)
    }

    override func openFile(_ file: Record) {
        let path = file.text("path")
        guard canRead(path) else { return }
        withAttachmentContext { [self] token in
            let bytes = try await readFile(path, message: file.text("message"))
            guard generation == token else { return }
            let page = try await Preview.make(bytes, name: file.text("name", "附件"))
            guard generation == token, viewIfLoaded?.window != nil, presentedViewController == nil else { return }
            present(page, animated: true)
        }
    }

    private func canRead(_ path: String) -> Bool { !path.contains("..") && !path.contains("\\") }

    override func fileData(_ path: String, message: String) async -> Data? {
        guard canRead(path) else { return nil }
        return try? await readFile(path, message: message)
    }

    /// 工具的相对路径以这个 Coda 的专属文件夹为准，附件、生成结果与共享文件夹在上一级。两处都找，先找更可能的。
    private func readFile(_ path: String, message: String) async throws -> Data {
        let store = current.text("storeId")
        let own = store.isEmpty || path.hasPrefix(store + "/") ? path : store + "/" + path
        let top = ["assets/", "shared/", "cd-"].contains { path.hasPrefix($0) }
        if api.device != nil {
            // 电脑只对手机开放附件与生成结果。手机自己生成的文件读手机里的原件，不必等传到电脑。
            var failure: Error = ServiceError("请在电脑上查看这个文件")
            if path.hasPrefix("assets/") {
                do { return try await api.data(.workspacesFilesRead, query: ["directory": directory, "path": path]) }
                catch { failure = error }
            }
            let phone = API()
            let digest = SHA256.hash(data: Data(message.utf8)).map { String(format: "%02x", $0) }.joined()
            guard root?.continuity.bound == true, !message.isEmpty,
                  let place = try? await phone.json(.botSessionFile, ["key": handoffKey, "path": path, "message": digest]).text("path") else { throw failure }
            let folder = try await phone.json(.botState).text("directory")
            return try await phone.data(.workspacesFilesRead, query: ["directory": folder, "path": place])
        }
        let places = own == path ? [path] : top ? [path, own] : [own, path]
        var failure: Error?
        for place in places {
            do { return try await api.data(.workspacesFilesRead, query: ["directory": directory, "path": place]) }
            catch { failure = failure ?? error }
        }
        throw failure ?? ServiceError("找不到这个文件")
    }

    @objc private func pauseSpeech() { stopSpeech() }

    private var canDictate: Bool {
        canWrite && !removing && !importing && !posting && dictation == nil && !currentFile.isEmpty &&
            attachmentPicker == nil && presentedViewController == nil
    }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        // 输入框有文字时长按交给系统光标和选区，只有空输入框长按才开始语音。
        canDictate && field.text.isEmpty && field.bounds.contains(touch.location(in: field))
    }

    private func stopSpeech() {
        finishingSpeech?.cancel()
        finishingSpeech = nil
        dictation = nil
        heldMic = false
        speech.cancel()
        if isViewLoaded {
            surface.setVoice(false)
            updateActions()
        }
    }

    @objc private func holdMic(_ sender: UILongPressGestureRecognizer) {
        switch sender.state {
        case .began:
            guard canDictate else { return }
            heldMic = true
            dictate()
        case .ended:
            if heldMic { finishSpeech() }
        case .cancelled, .failed:
            if heldMic { stopSpeech() }
        default: break
        }
    }

    private func finishSpeech() {
        heldMic = false
        guard let id = dictation, speech.recording else { stopSpeech(); return }
        speech.finish()
        TouchFeedback.play(.stop)
        surface.setVoice(false)
        updateActions()
        // 等待系统补完最后一个词。回到草稿后，任何手动编辑都优先于迟到的识别结果。
        finishingSpeech = Task { [weak self] in
            try? await Task.sleep(for: .seconds(2))
            if !Task.isCancelled && self?.dictation == id { self?.stopSpeech() }
        }
    }

    private func dictate() {
        guard canDictate else { return }
        let id = UUID()
        dictation = id
        let prefix = field.text ?? ""
        var previous = prefix
        field.resignFirstResponder()
        surface.setVoice(true)
        updateActions()
        TouchFeedback.play(.press)
        Task { [weak self, speech] in
            guard self?.dictation == id else { return }
            do {
                try await speech.begin(level: { [weak self] value in
                    if self?.dictation == id && self?.surface.listening == true { self?.surface.light.adjustLevel(value) }
                }) { [weak self] text, done, error in
                    guard let self, dictation == id else { return }
                    if field.text != previous { stopSpeech(); return }
                    if let text, !text.isEmpty {
                        previous = prefix + text
                        field.text = previous
                        surface.preview(text)
                        textViewDidChange(field)
                    }
                    let showFailure = error != nil && speech.recording && previous == prefix
                    if done { stopSpeech() }
                    if showFailure, let error { showError(error) }
                }
                guard let self, dictation == id else { return }
                surface.startTimer()
            } catch {
                guard let self, dictation == id else { return }
                stopSpeech()
                showError(error)
            }
        }
    }
}
