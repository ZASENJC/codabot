import UIKit

/// 只管理前台时机和界面状态。账号、绑定目标、消息去重与票据归 Rust 宿主。
@MainActor
final class BotContinuity {
    private var task: Task<Void, Never>?
    private var pending: Task<Void, Never>?
    private var merging: Task<ClientBotSync, Error>?
    private var transfer = UUID()
    private var needsRefresh = false
    private weak var approval: UIAlertController?
    private var api: API?
    private var version = UUID()
    private var binding = false
    private(set) var ready = false
    private(set) var status = "未绑定主工作机"
    private enum BindingState { case checking, unbound, bound }
    private var bindingState = BindingState.checking
    private(set) var primaryDevice: String?
    var bound: Bool { primaryDevice != nil && primaryDevice == api?.device }

    /// nil 表示尚未确认绑定或签名通道暂时不可用。只有明确未绑定才使用普通接力。
    func signedChannel(for connection: API) -> Bool? {
        guard connection.device != nil else { return false }
        guard connection == api else { return nil }
        switch bindingState {
        case .unbound: return false
        case .bound where ready: return true
        default: return nil
        }
    }
    var changed: ((Set<String>, Bool) -> Void)?

    deinit { task?.cancel(); pending?.cancel(); merging?.cancel() }

    func connect(_ next: API?, status: Record) {
        let primary = status.text("botPrimaryDevice").nilIfEmpty
        guard api != next || primary != primaryDevice || task == nil else { return }
        stop()
        api = next
        primaryDevice = primary
        bindingState = bound ? .bound : .checking
        guard let next else {
            let paused = status.flag("manualDisconnect") || status.text("mode") == "remote"
            update(primary == nil ? "未绑定主工作机" : paused ? "主工作机同步已暂停" : "等待连接主工作机 · 可在本机继续", ready: false)
            return
        }
        run(next, bind: false, presenter: nil)
    }

    func stop() {
        version = UUID()
        task?.cancel()
        pending?.cancel()
        transfer = UUID()
        if merging != nil { needsRefresh = true }
        merging?.cancel()
        merging = nil
        task = nil
        pending = nil
        approval?.dismiss(animated: true)
        approval = nil
        binding = false
        ready = false
        if !bound { bindingState = .checking }
    }

    func request(_ connection: API, from presenter: UIViewController, host: String) {
        guard !binding else { return }
        let replaced = primaryDevice != nil && connection.device != primaryDevice
        let warning = replaced ? "将停止与原工作机自动同步，原电脑的设备授权需单独撤回。\n\n" : ""
        presenter.confirm("绑定「\(host)」为主工作机？",
            warning + "登录后会自动合并两端的单聊、群聊和附件。删除也会同步，冲突保留副本。电脑会在本机核对校验码，并决定是否允许这台设备使用电脑内核。",
            button: "开始绑定") { [weak self, weak presenter] in
            guard let self, let presenter, connection == api else { return }
            stop()
            run(connection, bind: true, presenter: presenter)
        }
    }

    func refresh() {
        guard let api, !binding, merging == nil else { return }
        task?.cancel()
        run(api, bind: false, presenter: nil)
    }

    func afterTurn() {
        guard ready, !binding else { return }
        pending?.cancel()
        pending = Task { [weak self] in
            try? await Task.sleep(for: .seconds(1))
            if !Task.isCancelled { self?.refresh() }
        }
    }

    func forget(from page: UIViewController, beforeForget: @escaping () -> Void) {
        guard let primaryDevice, !binding else { return }
        let client = API(device: primaryDevice)
        page.confirm("解除主工作机绑定？", "停止自动同步，保留已有对话。此操作只清除当前设备的绑定。可在电脑的设备互联设置中撤销此设备授权。", button: "解除绑定", destructive: true) { [weak self, weak page] in
            guard let self, let page, self.primaryDevice == primaryDevice, !binding else { return }
            beforeForget()
            stop()
            let token = version
            binding = true
            update("正在解除绑定", ready: false)
            page.performTask { [weak self] in
                do {
                    _ = try await client.json(.botRelayPair, ["forget": true])
                    guard let self, version == token else { return }
                    binding = false
                    self.primaryDevice = nil
                    TouchFeedback.play(.success, from: page)
                    bindingState = .unbound
                    update("未绑定主工作机", ready: false)
                } catch {
                    guard let self, version == token else { return }
                    binding = false
                    update("无法解除绑定，请检查账号后重试", ready: false)
                    throw error
                }
            }
        }
    }

    private func update(_ message: String, ready: Bool, changedKeys: [String] = []) {
        self.ready = ready
        status = message
        let refreshAll = ready && needsRefresh
        if refreshAll { needsRefresh = false }
        changed?(Set(changedKeys), refreshAll)
    }

    /// 手动接续和定期同步合用同一次传输。切换账号、主机或退到后台后不接收旧结果。
    private func synchronize(_ connection: API) async throws -> ClientBotSync {
        if let merging { return try await merging.value }
        let id = UUID()
        transfer = id
        let job = Task { @MainActor [weak self] () throws -> ClientBotSync in
            let result: ClientBotSync
            do { result = try await connection.typed(.botRelaySync, body: [:]) }
            catch {
                // 失败前有的角色可能已经提交并推进游标，恢复时不能只依赖下次的变更列表。
                if self?.transfer == id { self?.needsRefresh = true }
                throw error
            }
            guard let self, transfer == id, api == connection else { throw CancellationError() }
            let label: String
            if result.pending > 0 { label = "\(result.pending) 个对话待同步" }
            else if result.conflicts > 0 { label = "已合并，保留 \(result.conflicts) 个冲突副本" }
            else if let missing = result.missingAttachments, missing > 0 { label = "对话已同步 · \(missing) 个附件缺少原件" }
            else { label = "已同步 · \(Date().formatted(date: .omitted, time: .shortened))" }
            update(label, ready: true, changedKeys: result.changedKeys)
            return result
        }
        merging = job
        defer { if transfer == id { merging = nil } }
        return try await job.value
    }

    enum HandoffUnavailable: LocalizedError {
        case offline
        var errorDescription: String? { "主工作机离线，可继续本机对话，恢复连接后再同步" }
    }

    private func isOffline(_ connection: API) async -> Bool {
        guard let id = connection.device, bound,
              let status = try? await API().json(.connectionDevices), status.flag("signedIn"),
              let host = status.rows("devices").first(where: { $0.text("deviceId") == id }),
              host.flag("enabled"), host["online"] as? Bool == false,
              api == connection, bound, !Task.isCancelled else { return false }
        return true
    }

    func prepareHandoff(_ key: String) async throws {
        guard let api, bound else { throw ServiceError("请先绑定主工作机") }
        func checkConflict(_ result: ClientBotSync) throws {
            if result.conflicts > 0 && result.changedKeys.contains(key) {
                throw ServiceError("已保留冲突副本，请先在会话列表中确认要接续哪一份", status: 409)
            }
        }
        let result: ClientBotSync
        do {
            // 在途的索引可能早于刚刚完成的发送。等它退出后至少再读一次新索引。
            if let ongoing = merging {
                let prior = transfer
                let previous = try await ongoing.value
                try api.validate()
                try checkConflict(previous)
                if transfer == prior { merging = nil }
            }
            guard ready, self.api == api else { throw ServiceError("主工作机连接尚未就绪") }
            result = try await synchronize(api)
        } catch let error as ServiceError {
            if [0, 502, 503, 504].contains(error.status), await isOffline(api) { throw HandoffUnavailable.offline }
            throw error
        }
        try api.validate()
        guard self.api == api && ready else { throw CancellationError() }
        guard !result.pendingKeys.contains(key) else {
            throw ServiceError("此对话尚未同步，请等待两端的回复或附件处理完成")
        }
        try checkConflict(result)
    }

    private func run(_ connection: API, bind: Bool, presenter: UIViewController?) {
        let token = UUID()
        version = token
        binding = bind
        let started = Date()
        let name = UIDevice.current.userInterfaceIdiom == .pad ? "iPad · Coda Bot" : "iPhone · Coda Bot"
        task = Task { [weak self, weak presenter] in
            var explicit = bind
            while !Task.isCancelled {
                guard let self, token == version else { return }
                var interval = 45
                do {
                    let pair = try await connection.json(.botRelayPair, ["name": name, "bind": explicit])
                    guard token == version else { return }
                    switch pair.text("status") {
                    case "ready":
                        approval?.dismiss(animated: true)
                        approval = nil
                        if explicit, let presenter { TouchFeedback.play(.success, from: presenter) }
                        binding = false
                        explicit = false
                        primaryDevice = connection.device
                        bindingState = .bound
                        if !ready { update("正在同步对话", ready: true) }
                        let result = try await synchronize(connection)
                        guard token == version else { return }
                        interval = result.pending > 0 || result.conflicts > 0 ? 12 : 45
                    case "pending":
                        bindingState = .checking
                        guard explicit, let presenter, Date().timeIntervalSince(started) < 175 else {
                            throw ServiceError("请重新绑定主工作机并在电脑批准")
                        }
                        let code = pair.text("code")
                        update("等待电脑批准 · \(code)", ready: false)
                        if approval == nil {
                            let alert = UIAlertController(title: "校验码  \(code)", message: "在电脑的「设置 → 设备互联 → Bot 主工作机」核对并批准。", preferredStyle: .alert)
                            alert.addAction(dialogAction(title: "取消", style: .cancel) { [weak self] _ in
                                self?.stop()
                                self?.update("绑定已取消", ready: false)
                            })
                            approval = alert
                            presenter.present(alert, animated: true)
                        }
                        interval = 3
                    case "unbound":
                        bindingState = .unbound
                        if primaryDevice == connection.device { primaryDevice = nil }
                        update(primaryDevice == nil ? "未绑定主工作机" : "已连接其他电脑 · 自动同步暂停", ready: false)
                        task = nil
                        return
                    default:
                        bindingState = .checking
                        throw ServiceError("无法确认主工作机绑定状态")
                    }
                } catch is CancellationError { return }
                catch {
                    guard token == version, !Task.isCancelled else { return }
                    approval?.dismiss(animated: true)
                    approval = nil
                    binding = false
                    update(error.localizedDescription, ready: false)
                    if explicit { presenter?.showError(error); explicit = false }
                    if let failure = error as? ServiceError, [401, 403, 404].contains(failure.status) {
                        bindingState = .checking
                        task = nil
                        return
                    }
                }
                do { try await Task.sleep(for: .seconds(interval)) } catch { return }
            }
        }
    }
}
