import UIKit
import SafariServices

final class SettingsPage: ListPage, SFSafariViewControllerDelegate {
    private weak var root: RootTabs?
    private var polling: Task<Void, Never>?
    private weak var safari: SFSafariViewController?
    var onChange: (() -> Void)?
    /// 从未登录入口打开：读取账号状态并显示后直接开始登录。成功后单独打开的设置页连同浏览器一起关闭，从设备列表进入的返回上一页。
    var signsInOnOpen = false
    private var closesAfterSignIn = false
    private var appeared = false
    private var pendingStatus: Record?

    init(_ root: RootTabs) {
        self.root = root
        super.init("设置")
        source = { [weak self] in try await self?.loadSettings() ?? [] }
    }
    required init?(coder: NSCoder) { nil }
    deinit { polling?.cancel() }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        appeared = true
        beginSignIn()
    }

    private func beginSignIn() {
        guard signsInOnOpen, appeared, let status = pendingStatus, presentedViewController == nil else { return }
        signsInOnOpen = false
        guard !status.flag("signedIn") else { return }
        closesAfterSignIn = true
        login(status)
    }

    private func loadSettings() async throws -> [Section] {
        let api = API()
        let settings = try await api.json(.settingsGet)
        let status = (try? await api.json(.desktopAccountStatus)) ?? [:]
        if signsInOnOpen {
            pendingStatus = status
            beginSignIn()
        }
        let user = status.object("user")
        var account: [Item] = []
        if status.flag("signedIn") {
            let sites = status.rows("sites")
            func channel(_ id: String) -> String {
                sites.first { $0.text("id") == id }?.text("label", id) ?? id
            }
            account.append(Item(user.text("displayName", user.text("username", "Coda")), channel(status.text("tenant")), symbol: "person.circle.fill"))
            if let value = status["botOwnership"] as? Record,
               let owner = try? JSONDecoder().decode(ClientBotOwnership.self, from: JSONSerialization.data(withJSONObject: value)) {
                if owner.matches {
                    account.append(Item("本机对话属于当前账号", symbol: "checkmark.circle"))
                } else {
                    let hint = [owner.tenant.map(channel), owner.usernameHint].compactMap { $0 }.joined(separator: " · ")
                    let original = hint.nilIfEmpty ?? "首次在本机登录的账号（未保存账号提示）"
                    account.append(Item("本机对话属于其他账号", "请退出后切回\(original)。新建角色不会改变归属。",
                                        symbol: "exclamationmark.triangle"))
                }
            }
            account.append(Item("退出登录", symbol: "rectangle.portrait.and.arrow.right") { [weak self] in
                self?.confirm("退出登录？", "手机上的会话会保留。", button: "退出登录", destructive: true) {
                    self?.performTask {
                        _ = try await api.json(.desktopAccountLogout, [:])
                        self?.changed()
                    }
                }
            })
        } else {
            account.append(Item("登录 Coda", symbol: "person.crop.circle") { [weak self] in self?.login(status) })
        }
        if let value = status["botSpace"] as? Record,
           let space = try? JSONDecoder().decode(ClientBotSpace.self, from: JSONSerialization.data(withJSONObject: value)) {
            let title = space.pending ? "取消切换" : (space.independent ? "返回原空间" : "使用独立空间")
            let target = space.independent ? "原空间" : "独立空间"
            let detail = space.independent
                ? "返回后恢复原空间的对话和设置。独立空间的数据会保留，登录账号不变。"
                : "当前账号将使用单独的对话、附件、设置和设备授权。首次使用需重新配置，原空间的数据会保留。"
            let pending = "下次启动将进入\(target)。请从多任务界面关闭 Coda 再打开，核对账号后重新连接并绑定主工作机。"
            account.append(Item(title, space.pending ? pending : detail, symbol: "arrow.triangle.2.circlepath") { [weak self] in
                let change: () -> Void = { [weak self] in
                    self?.performTask {
                        let body = try ClientBotSpaceChange(revision: space.revision).fields()
                        _ = try await api.json(.desktopAccountSpace, body)
                        self?.reload()
                    }
                }
                if space.pending { change() }
                else { self?.confirm(title, detail + " 关闭并重新打开 Coda 后生效。", button: "下次启动时切换") { change() } }
            })
        }
        let enabled = settings.object("memory").flag("enabled", true)
        let memory = Item("自动记忆", symbol: "brain",
                          accessory: enabled ? .checkmark : UITableViewCell.AccessoryType.none) { [weak self] in
            self?.confirm(enabled ? "关闭记忆？" : "开启记忆？",
                          enabled ? "已有记忆会保留。" : "会消耗模型额度。",
                          button: enabled ? "关闭" : "开启") {
                self?.performTask {
                    var snapshot = try await api.json(.settingsGet)
                    var prefs = snapshot.object("memory")
                    prefs["enabled"] = !enabled
                    snapshot["memory"] = prefs
                    _ = try await api.json(.settingsSave, ["settings": snapshot])
                    if let self { TouchFeedback.play(.success, from: self) }
                    self?.reload()
                }
            }
        }
        return [
            Section("账号", account),
            Section("连接与模型", [
                Item("连接电脑", root?.computer.text("name") ?? "", symbol: "desktopcomputer") { [weak self] in
                    guard let self, let root else { return }
                    root.selectComputer(from: self) { [weak self] in self?.reload() }
                },
                Item("自定义供应商", symbol: "square.stack.3d.up") { [weak self] in
                    self?.navigationController?.pushViewController(ProvidersPage(), animated: true)
                }
            ]),
            Section("本机 Coda", [
                Item("个性化", symbol: "person.text.rectangle") { [weak self] in
                    self?.editDocument("persona", title: "个性化")
                }, memory,
                Item("全局记忆", symbol: "book.closed") { [weak self] in self?.editDocument("memory", title: "全局记忆") }
            ]),
            Section("", [Item("本版更新", Bundle.main.object(forInfoDictionaryKey: "codaVersion") as? String ?? "",
                              symbol: "info.circle") { [weak self] in
                self?.performTask {
                    let notes: ClientReleaseNotes = try await api.typed(.clientReleaseNotes)
                    self?.navigationController?.pushViewController(TextPage("Coda Bot " + notes.version, text: notes.content), animated: true)
                }
            }])
        ]
    }

    private func editDocument(_ kind: String, title: String) {
        let api = API()
        performTask { [self] in
            let doc = try await api.json(.settingsPersonalizationGet, query: ["document": kind])
            sheet(TextPage(title, text: doc.text("content")) { text in
                _ = try await api.json(.settingsPersonalizationSave, [
                    "document": kind, "content": text, "revision": doc.text("revision")
                ])
            })
        }
    }

    private func changed() {
        TouchFeedback.play(.success, from: self)
        root?.resetAccount()
        reload()
        onChange?()
    }

    private func login(_ status: Record) {
        let sites = status.rows("sites").filter { $0.flag("available") }
        if sites.count < 2 {
            startLogin(sites.first?.text("id"))
        } else {
            choose("登录渠道", rows: sites.map { Item($0.text("label"), id: $0.text("id")) }) { [weak self] ids in
                self?.startLogin(ids.first)
            }
        }
    }

    private func startLogin(_ site: String?) {
        guard polling == nil else { return }
        let api = API()
        polling = Task { [weak self] in
            defer {
                self?.polling = nil
                self?.navigationItem.prompt = nil
            }
            do {
                let login = try await api.json(.desktopAccountStart, site.map { ["siteId": $0] } ?? [:])
                guard let url = URL(string: login.text("verificationUri")), url.scheme == "https" else {
                    throw ServiceError("登录地址不可用")
                }
                let browser = SFSafariViewController(url: url)
                browser.dismissButtonStyle = .cancel
                browser.delegate = self
                self?.safari = browser
                self?.present(browser, animated: true)
                while !Task.isCancelled && self != nil {
                    try await Task.sleep(for: .seconds(1))
                    let outcome: ClientLoginProgress = try await api.typed(.desktopAccountPoll, body: [:])
                    switch outcome.state {
                    case "pending":
                        if outcome.completing == true {
                            self?.navigationItem.prompt = "正在登录…"
                            if self?.safari?.presentingViewController != nil { self?.safari?.dismiss(animated: true) }
                        }
                        continue
                    case "authenticated":
                        self?.leaveAfterSignIn()
                        self?.changed()
                        return
                    default: throw ServiceError(outcome.message?.nilIfEmpty ?? "登录已过期，请重试")
                    }
                }
            } catch is CancellationError {
            } catch {
                if let safari = self?.safari {
                    safari.dismiss(animated: true) { self?.showError(error) }
                } else { self?.showError(error) }
            }
        }
    }

    private func leaveAfterSignIn() {
        let browser = safari?.presentingViewController == nil ? nil : safari
        guard closesAfterSignIn, let navigation = navigationController else {
            browser?.dismiss(animated: true)
            return
        }
        if navigation.viewControllers.first === self {
            navigation.presentingViewController?.dismiss(animated: true)
            return
        }
        let back = { [weak navigation] in _ = navigation?.popViewController(animated: true) }
        if let browser { browser.dismiss(animated: true, completion: back) } else { back() }
    }

    func safariViewControllerDidFinish(_ controller: SFSafariViewController) {
        polling?.cancel()
        reload()
    }
}

final class ProvidersPage: ListPage {
    init() {
        super.init("自定义供应商", empty: "还没有自定义供应商")
        navigationItem.rightBarButtonItem = buttonItem("plus", "添加供应商") { [weak self] in self?.edit([:]) }
        source = { [weak self] in
            let providers = try await API().json(.desktopProvidersList).rows("items")
            return [Section("", providers.map { p in
                Item(p.text("name"), p.text("baseUrl"), symbol: "network") { [weak self] in self?.edit(p) }
            })]
        }
    }
    required init?(coder: NSCoder) { nil }

    private func edit(_ p: Record) {
        let form = ProviderEditor(p)
        form.onChange = { [weak self] in self?.reload() }
        sheet(form)
    }
}
