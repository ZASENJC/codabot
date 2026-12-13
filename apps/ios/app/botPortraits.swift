import UIKit

/// 每个 Bot 页面只读自己执行端的头像。列表、开场和消息共享同一次读取。
@MainActor
final class BotPortraits {
    private let api: API
    private var directory = ""
    private var allowed: Set<String> = []
    private let cache = NSCache<NSString, UIImage>()
    private var loading: [String: Task<UIImage?, Never>] = [:]
    private var unavailable = Set<String>()
    private(set) var byMember: [String: String] = [:]

    init(api: API) {
        self.api = api
        cache.countLimit = 64
    }

    deinit { loading.values.forEach { $0.cancel() } }

    func update(directory: String, bots: [Record]) {
        let members = bots.reduce(into: [String: String]()) { entries, bot in
            if let file = bot.text("file").nilIfEmpty { entries[file] = bot.text("avatar", "codaAvatar") }
        }
        let paths = Set(members.values.filter {
            $0.hasPrefix("assets/avatars/") &&
            $0.range(of: #"\Aassets/avatars/[a-f0-9]{16}\.(png|jpg|webp|gif)\z"#, options: .regularExpression) != nil
        })
        if directory != self.directory || paths != allowed {
            loading.values.forEach { $0.cancel() }
            loading.removeAll()
            cache.removeAllObjects()
        }
        unavailable.removeAll()
        self.directory = directory
        byMember = members
        allowed = paths
    }

    func image(_ path: String, ready: @escaping (UIImage) -> Void) -> UIImage? {
        guard path.hasPrefix("assets/") else { return roleImage(path) }
        guard allowed.contains(path), !unavailable.contains(path), !directory.isEmpty,
              (try? api.validate()) != nil else { return ClientProduct.bot.logo }
        if let image = cache.object(forKey: path as NSString) { return image }
        let request = loading[path] ?? fetch(path)
        Task { [weak self] in
            guard let image = await request.value, !request.isCancelled, let self,
                  allowed.contains(path), (try? api.validate()) != nil else { return }
            ready(image)
        }
        return ClientProduct.bot.logo
    }

    private func fetch(_ path: String) -> Task<UIImage?, Never> {
        let request = Task { [weak self, api, directory] () -> UIImage? in
            defer { if !Task.isCancelled { self?.loading[path] = nil } }
            guard let bytes = try? await api.data(.workspacesFilesRead, query: ["directory": directory, "path": path]),
                  !Task.isCancelled, bytes.count <= 5 * 1024 * 1024, let image = UIImage(data: bytes),
                  let thumb = await image.byPreparingThumbnail(ofSize: CGSize(width: 288, height: 288)),
                  !Task.isCancelled, (try? api.validate()) != nil else {
                // 流式更新会频繁重绘同一头像。失败时等下次刷新角色列表再试。
                if !Task.isCancelled { self?.unavailable.insert(path) }
                return nil
            }
            self?.cache.setObject(thumb, forKey: path as NSString)
            return thumb
        }
        loading[path] = request
        return request
    }
}
