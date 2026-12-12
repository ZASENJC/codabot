import UIKit

/// 只管理前台时机和界面状态。账号、绑定目标、消息去重与票据归 Rust 宿主。
@MainActor
final class BotContinuity {
    private var task: Task<Void, Never>?
    private var pending: Task<Void, Never>?
    private weak var approval: UIAlertController?
    private var api: API?
    private var version = UUID()
    private var binding = false
    private(set) var ready = false
    private(set) var status = "未绑定主工作机"
    var changed: ((Bool) -> Void)?

    deinit { task?.cancel(); pending?.cancel() }

    func connect(_ next: API?) {
        guard api != next || task == nil else { return }
        stop()
        api = next
        guard let next else { update("本机对话", ready: false); return }
        run(next, bind: false, presenter: nil)
    }

    func stop() {
        version = UUID()
        task?.cancel()
        pending?.cancel()
        task = nil
        pending = nil
        approval?.dismiss(animated: true)
        approval = nil
        binding = false
        ready = false
    }

    func request(_ connection: API, from presenter: UIViewController, host: String) {
        guard !binding else { return }
        presenter.confirm("绑定「\(host)」为主工作机？",
            "登录后会自动合并两端的单聊、群聊和附件。删除也会同步，冲突保留副本。电脑会在本机核对校验码，并决定是否允许这台设备使用电脑内核。",
            button: "开始绑定") { [weak self, weak presenter] in
            guard let self, let presenter, connection == api else { return }
            stop()
            run(connection, bind: true, presenter: presenter)
        }
    }

    func refresh() {
        guard let api, !binding else { return }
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

    func forget(from page: UIViewController) {
        guard let api else { return }
        page.confirm("解除主工作机绑定？", "停止自动同步，保留已有对话。可在电脑的设备互联设置中撤销此设备授权。", button: "解除绑定") { [weak self, weak page] in
            guard let self, self.api == api else { return }
            stop()
            page?.performTask { [weak self] in
                _ = try await api.json(.botRelayPair, ["forget": true])
                self?.update("未绑定主工作机", ready: false)
            }
        }
    }

    private func update(_ message: String, ready: Bool, reload: Bool = false) {
        self.ready = ready
        status = message
        changed?(reload)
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
                        binding = false
                        explicit = false
                        update("正在同步对话", ready: true)
                        let result = try await connection.json(.botRelaySync, [:])
                        guard token == version else { return }
                        let waiting = result.number("pending")
                        let changes = result.number("changed")
                        let conflicts = result.number("conflicts")
                        let label = waiting > 0 ? "\(waiting) 个对话待同步" : conflicts > 0 ? "已合并，保留 \(conflicts) 个冲突副本" : "已同步 · \(Date().formatted(date: .omitted, time: .shortened))"
                        update(label, ready: true, reload: changes > 0)
                        interval = waiting > 0 || conflicts > 0 ? 12 : 45
                    case "pending":
                        guard explicit, let presenter, Date().timeIntervalSince(started) < 175 else {
                            throw ServiceError("请重新绑定主工作机并在电脑批准")
                        }
                        let code = pair.text("code")
                        update("等待电脑批准 · \(code)", ready: false)
                        if approval == nil {
                            let alert = UIAlertController(title: "校验码  \(code)", message: "在电脑的「设置 → 设备互联 → Bot 主工作机」核对并批准。", preferredStyle: .alert)
                            alert.addAction(UIAlertAction(title: "取消", style: .cancel) { [weak self] _ in
                                self?.stop()
                                self?.update("绑定已取消", ready: false)
                            })
                            approval = alert
                            presenter.present(alert, animated: true)
                        }
                        interval = 3
                    default:
                        update("未绑定主工作机", ready: false)
                        task = nil
                        return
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
                        task = nil
                        return
                    }
                }
                do { try await Task.sleep(for: .seconds(interval)) } catch { return }
            }
        }
    }
}
