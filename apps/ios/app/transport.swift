import Foundation

typealias Record = [String: Any]

extension Dictionary where Key == String, Value == Any {
    func text(_ name: String, _ fallback: String = "") -> String {
        guard let value = self[name] as? String, !value.isEmpty else { return fallback }
        return value
    }
    func flag(_ name: String, _ fallback: Bool = false) -> Bool { self[name] as? Bool ?? fallback }
    func number(_ name: String) -> Int { (self[name] as? NSNumber)?.intValue ?? 0 }
    func object(_ name: String) -> Record { self[name] as? Record ?? [:] }
    func rows(_ name: String) -> [Record] { self[name] as? [Record] ?? [] }
}

extension String {
    var trimmed: String { trimmingCharacters(in: .whitespacesAndNewlines) }
    var nilIfEmpty: String? { isEmpty ? nil : self }
}

struct ServiceError: LocalizedError {
    let message: String
    let status: Int
    let details: Record
    init(_ text: String, status: Int = 0, details: Record = [:]) {
        self.message = text
        self.status = status
        self.details = details
    }
    var errorDescription: String? { message }
}

private final class Packet {
    var data = Data()
}

private func receiveBytes(_ raw: UnsafeMutableRawPointer?, _ bytes: UnsafePointer<UInt8>?, _ size: Int) {
    guard let raw, let bytes else { return }
    Unmanaged<Packet>.fromOpaque(raw).takeUnretainedValue().data = Data(bytes: bytes, count: size)
}

private func offMain<T>(_ body: @escaping () throws -> T) async throws -> T {
    try await withCheckedThrowingContinuation { continuation in
        DispatchQueue.global(qos: .userInitiated).async {
            continuation.resume(with: Result { try body() })
        }
    }
}

private final class Call: @unchecked Sendable {
    private let handle: OpaquePointer

    init(info: Data, body: Data) throws {
        let pointer = info.withUnsafeBytes { meta in
            body.withUnsafeBytes { bytes in
                codaIosOpen(meta.bindMemory(to: UInt8.self).baseAddress, info.count,
                            bytes.bindMemory(to: UInt8.self).baseAddress, body.count)
            }
        }
        guard let pointer else { throw ServiceError("请求无效或本机服务尚未启动") }
        handle = pointer
    }

    deinit { codaIosClose(handle) }

    func next() async throws -> (Int, Data) {
        try Task.checkCancellation()
        let result = try await withTaskCancellationHandler {
            try await offMain { [self] in
                let packet = Packet()
                let kind = codaIosRead(handle, Unmanaged.passUnretained(packet).toOpaque(), receiveBytes)
                return (Int(kind), packet.data)
            }
        } onCancel: { [self] in codaIosCancel(handle) }
        try Task.checkCancellation()
        if result.0 < 0 { throw ServiceError("连接已中断，请刷新后核对结果") }
        return result
    }
}

@MainActor
enum Native {
    private(set) static var generation = 0
    private(set) static var remoteRevision = 0
    static func invalidate() { generation &+= 1 }
    static func disconnect() { remoteRevision &+= 1 }

    static func start() async throws {
        let base = try FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask,
                                                appropriateFor: nil, create: true)
        var folder = base.appendingPathComponent("coda", isDirectory: true)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true,
                                                attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication])
        var options = URLResourceValues()
        options.isExcludedFromBackup = true
        try folder.setResourceValues(options)
        let defaults = UserDefaults.standard
        let id = defaults.string(forKey: "device") ?? UUID().uuidString.lowercased()
        defaults.set(id, forKey: "device")
        let config: Record = [
            "directory": folder.resolvingSymlinksInPath().path,
            "device": id,
            "name": "Coda Bot · " + (ProcessInfo.processInfo.isiOSAppOnMac ? "Mac" : "iOS"),
            "version": Bundle.main.object(forInfoDictionaryKey: "codaVersion") as? String ?? ""
        ]
        let input = try JSONSerialization.data(withJSONObject: config)
        try await offMain {
            let error = Packet()
            let ok = input.withUnsafeBytes {
                codaIosStart($0.bindMemory(to: UInt8.self).baseAddress, input.count,
                             Unmanaged.passUnretained(error).toOpaque(), receiveBytes)
            }
            if !ok { throw ServiceError(String(data: error.data, encoding: .utf8) ?? "启动失败") }
        }
    }
}

/// 每个页面保留自己的执行端。连接更换后旧页面的写入不会重定向到下一台电脑。
@MainActor
struct API: Equatable {
    let device: String?
    let lease: String?
    let generation: Int
    let remoteRevision: Int
    init(device: String? = nil, lease: String? = nil) {
        self.device = device
        self.lease = lease
        self.generation = Native.generation
        self.remoteRevision = Native.remoteRevision
    }

    func scoped(_ id: String) throws -> API {
        try validate()
        return API(device: device, lease: id)
    }

    func validate() throws {
        try Task.checkCancellation()
        if generation != Native.generation || (device != nil && remoteRevision != Native.remoteRevision) { throw CancellationError() }
    }

    private func request(_ path: String, _ method: String, _ body: Record?, _ query: [String: String],
                         bytes: Data? = nil, onOpen: (() async -> Void)? = nil,
                         event: ((Record) throws -> Void)? = nil) async throws -> Data {
        try validate()
        var components = URLComponents()
        components.path = path
        if !query.isEmpty {
            components.queryItems = query.sorted { $0.key < $1.key }.map { URLQueryItem(name: $0.key, value: $0.value) }
            components.percentEncodedQuery = components.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%2B")
        }
        guard let route = components.string else { throw ServiceError("请求路径无效") }
        var envelope: Record = ["path": route, "method": method]
        envelope["device"] = device
        envelope["lease"] = lease
        let info = try JSONSerialization.data(withJSONObject: envelope)
        let call = try await offMain {
            let payload = try bytes ?? body.map { try JSONSerialization.data(withJSONObject: $0) } ?? Data()
            return try Call(info: info, body: payload)
        }
        let (status, _) = try await call.next()
        try validate()
        let ok = (200...299).contains(status)
        if ok, let onOpen {
            await onOpen()
            try validate()
        }
        var buffer = Data()
        func emit(_ bytes: Data) throws {
            if bytes.allSatisfy({ $0 <= 32 }) { return }
            guard let item = try JSONSerialization.jsonObject(with: bytes) as? Record else {
                throw ServiceError("无法读取事件流")
            }
            try event?(item)
        }
        while true {
            let (kind, chunk) = try await call.next()
            try validate()
            if kind == 0 { break }
            if kind != 1 { throw ServiceError("响应格式错误") }
            buffer.append(chunk)
            if event != nil && ok {
                while let end = buffer.firstIndex(of: 10) {
                    try emit(buffer[..<end])
                    buffer.removeSubrange(...end)
                }
            }
            guard buffer.count <= (event == nil ? 100 : 16) * 1024 * 1024 else {
                throw ServiceError("返回内容过大，请缩小范围")
            }
        }
        if !ok {
            let error = (try? JSONSerialization.jsonObject(with: buffer)) as? Record ?? [:]
            #if targetEnvironment(simulator)
            if error.object("data").text("code") == "PROVIDER_VAULT_UNAVAILABLE" {
                throw ServiceError("模拟器无法访问钥匙串。请确认设备已解锁，并使用 Xcode 默认的本地签名重新构建。", status: status)
            }
            #endif
            let fallback = [401: "请重新登录", 402: "模型额度不足", 403: "请在电脑上完成此操作",
                            409: "状态有变化，请刷新后确认", 429: "请求过于频繁，请稍后再试",
                            502: "设备或上游服务暂时不可用", 503: "服务暂时不可用"]
            throw ServiceError(error.text("message", fallback[status] ?? "请求失败（\(status)）"),
                               status: status, details: error)
        }
        if event != nil { try emit(buffer) }
        return buffer
    }

    func json(_ endpoint: Endpoint, _ body: Record? = nil, query: [String: String] = [:],
              bytes: Data? = nil) async throws -> Record {
        let data = try await request(endpoint.path, endpoint.method, body, query, bytes: bytes)
        if data.isEmpty { return [:] }
        let record = try await offMain { () throws -> Record in
            let raw = try JSONSerialization.jsonObject(with: data, options: .fragmentsAllowed)
            let object = raw as? Record
            if let code = object?["code"] as? Int, code != 200 {
                throw ServiceError(object?.text("message", "请求失败") ?? "请求失败", status: code)
            }
            let value = object?["code"] is Int ? object?["data"] ?? NSNull() : raw
            if let rows = value as? [Record] { return ["items": rows] }
            return value as? Record ?? ["value": value]
        }
        try validate()
        return record
    }

    func typed<T: Decodable>(_ endpoint: Endpoint, body: Record? = nil) async throws -> T {
        let response = try await json(endpoint, body)
        return try JSONDecoder().decode(T.self, from: JSONSerialization.data(withJSONObject: response))
    }

    /// 电脑 Bot 不下放电脑的自定义供应商；Harness 接管会话与电脑本机同权，可以带上。
    func models(includeCustom: Bool = false) async throws -> [ClientModel] {
        let items = try await json(.aiModels).rows("items")
        let models = try await offMain {
            try JSONDecoder().decode([ClientModel].self, from: JSONSerialization.data(withJSONObject: items))
        }
        try validate()
        return models.filter { includeCustom || device == nil || ($0.customProviderId == nil && !$0.modelId.hasPrefix("custom:")) }
    }

    func stream(_ endpoint: Endpoint, _ body: Record? = nil, query: [String: String] = [:],
                onOpen: (() async -> Void)? = nil, event: @escaping (Record) throws -> Void) async throws {
        _ = try await request(endpoint.path, endpoint.method, body, query, onOpen: onOpen, event: event)
    }

    func data(_ endpoint: Endpoint, query: [String: String]) async throws -> Data {
        try await request(endpoint.path, endpoint.method, nil, query)
    }
}

extension Encodable {
    func fields() throws -> Record {
        guard let value = try JSONSerialization.jsonObject(with: JSONEncoder().encode(self)) as? Record else {
            throw ServiceError("无法编码请求")
        }
        return value
    }
}
