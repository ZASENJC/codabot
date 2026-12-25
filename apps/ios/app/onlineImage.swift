import ImageIO
import UIKit
import UniformTypeIdentifiers

/// 会话文件夹里的文件。正文里的相对路径换成内部地址，只由对话页按路径读取，不交给系统打开。
enum WorkFile {
    private static let scheme = "codafile"

    static func link(_ url: URL) -> URL? {
        guard url.scheme == nil, url.host == nil, let path = clean(url.relativePath) else { return nil }
        var parts = URLComponents()
        parts.scheme = scheme
        parts.host = ""
        parts.path = "/" + path
        return parts.url
    }

    static func path(_ url: URL) -> String? {
        url.scheme == scheme ? clean(String(url.path.dropFirst())) : nil
    }

    /// 只认文件夹内带扩展名的文件，隐藏目录和越界路径不成链接。
    private static func clean(_ raw: String) -> String? {
        let path = raw.hasPrefix("./") ? String(raw.dropFirst(2)) : raw
        guard !path.isEmpty, !path.hasPrefix("/"), !path.contains("\\"), !(path as NSString).pathExtension.isEmpty,
              path.split(separator: "/", omittingEmptySubsequences: false).allSatisfy({ !$0.isEmpty && !$0.hasPrefix(".") }) else { return nil }
        return path
    }
}

/// 对话里的在线图片。只向公开的 HTTPS 地址请求，不带 Cookie，图片只留在内存。
enum OnlineImage {
    struct Link: Equatable {
        let url: URL
        var caption: String
    }

    final class Picture {
        let image: UIImage
        let data: Data
        init(image: UIImage, data: Data) { self.image = image; self.data = data }
    }

    private static let limit = 20 * 1024 * 1024
    private static let cache: NSCache<NSURL, Picture> = {
        let cache = NSCache<NSURL, Picture>()
        cache.countLimit = 80
        cache.totalCostLimit = 48 * 1024 * 1024
        return cache
    }()
    private static let session: URLSession = {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.urlCache = nil
        configuration.httpCookieStorage = nil
        configuration.httpShouldSetCookies = false
        configuration.timeoutIntervalForRequest = 15
        configuration.timeoutIntervalForResource = 30
        return URLSession(configuration: configuration)
    }()

    /// 跳转后的地址同样只接受公开的 HTTPS。
    private final class Redirects: NSObject, URLSessionTaskDelegate {
        func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                        newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
            let allowed = request.url?.scheme?.lowercased() == "https" && request.url.flatMap(OnlineImage.accept) != nil
            completionHandler(allowed ? request : nil)
        }
    }

    /// 可以请求的图片地址。HTTP 换成 HTTPS，带登录信息、本机和内网地址不请求。
    static func accept(_ url: URL) -> URL? {
        guard var parts = URLComponents(url: url, resolvingAgainstBaseURL: true),
              ["https", "http"].contains(parts.scheme?.lowercased() ?? ""), parts.user == nil, parts.password == nil,
              let host = parts.host?.lowercased(), host.contains("."), !host.contains(":"),
              !host.hasSuffix(".local"), !host.hasSuffix(".lan"), !host.hasSuffix(".internal"),
              // 数字地址的末段没有字母，十六进制写法以 0x 开头。
              let last = host.split(separator: ".").last, last.contains(where: \.isLetter), !last.hasPrefix("0x") else { return nil }
        if parts.scheme?.lowercased() == "http" {
            guard parts.port == nil || parts.port == 80 else { return nil }
            parts.scheme = "https"
            parts.port = nil
        }
        return parts.url
    }

    /// 普通链接只有看得出是图片时才显示成图片：图片扩展名，或高德的图片服务。
    static func recognize(_ url: URL?) -> URL? {
        guard let url, let host = url.host?.lowercased() else { return nil }
        let picture = ["png", "jpg", "jpeg", "gif", "webp", "heic", "avif", "bmp"].contains(url.pathExtension.lowercased())
        let amap = (host.hasSuffix(".autonavi.com") && url.path.hasPrefix("/showpic/")) || host == "aos-comment.amap.com"
        return picture || amap ? accept(url) : nil
    }

    /// 正文里直接写出的图片地址。
    static func find(in text: String) -> [(Range<String.Index>, URL)] {
        var result: [(Range<String.Index>, URL)] = []
        var start = text.startIndex
        while let range = text.range(of: "https?://[^\\s<>\"'`，。；、（）()【】「」]+", options: [.regularExpression, .caseInsensitive],
                                     range: start..<text.endIndex) {
            start = range.upperBound
            if let url = recognize(URL(string: String(text[range]))) { result.append((range, url)) }
        }
        return result
    }

    static func cached(_ url: URL) -> Picture? { cache.object(forKey: url as NSURL) }

    static func load(_ source: URL) async -> Picture? {
        guard let url = accept(source) else { return nil }
        if let known = cached(url) { return known }
        // 先落到临时文件再看大小，超大文件不占内存。
        guard let (file, response) = try? await session.download(from: url, delegate: Redirects()) else { return nil }
        defer { try? FileManager.default.removeItem(at: file) }
        guard let http = response as? HTTPURLResponse, (200...299).contains(http.statusCode),
              let size = try? file.resourceValues(forKeys: [.fileSizeKey]).fileSize, size <= limit,
              let data = try? Data(contentsOf: file) else { return nil }
        guard let picture = await decode(data) else { return nil }
        cache.setObject(picture, forKey: url as NSURL, cost: data.count + (picture.image.cgImage.map { $0.bytesPerRow * $0.height } ?? 0))
        return picture
    }

    static func decode(_ data: Data) async -> Picture? {
        await Task.detached(priority: .userInitiated) { () -> Picture? in
            guard let source = CGImageSourceCreateWithData(data as CFData, nil),
                  let image = CGImageSourceCreateThumbnailAtIndex(source, 0, [
                    kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
                    kCGImageSourceShouldCacheImmediately: true, kCGImageSourceThumbnailMaxPixelSize: 1000
                  ] as CFDictionary) else { return nil }
            return Picture(image: UIImage(cgImage: image), data: data)
        }.value
    }

    static func fileName(_ picture: Picture, caption: String) -> String {
        let kind = CGImageSourceCreateWithData(picture.data as CFData, nil).flatMap(CGImageSourceGetType)
            .flatMap { UTType($0 as String)?.preferredFilenameExtension } ?? "jpg"
        let name = caption.replacingOccurrences(of: "/", with: " ").trimmed.nilIfEmpty ?? "图片"
        return "\(name.prefix(40)).\(kind)"
    }
}

extension UIView {
    /// 所在页面，供卡片内容打开全屏页。
    var hostPage: UIViewController? {
        var item: UIResponder? = self
        while let current = item {
            if let page = current as? UIViewController { return page }
            item = current.next
        }
        return nil
    }
}

/// 一行图片。高度固定，图片加载前后不会推动对话，宽度按原图比例变化。
final class ImageRail: UIView {
    private static let side: CGFloat = 176
    private let scroll = UIScrollView()
    private let row = UIStackView()
    private let captioned: Bool
    private let count: Int
    private var captionHeight: CGFloat { captioned ? ceil(UIFont.preferredFont(forTextStyle: .caption1).lineHeight) + 6 : 0 }
    var height: CGFloat { Self.side + captionHeight }
    var preferredWidth: CGFloat { count > 1 ? 592 : 264 }

    init(_ links: [OnlineImage.Link]) {
        captioned = links.contains { !$0.caption.isEmpty }
        count = links.count
        super.init(frame: .zero)
        scroll.showsHorizontalScrollIndicator = false
        scroll.alwaysBounceHorizontal = links.count > 1
        scroll.contentInsetAdjustmentBehavior = .never
        row.spacing = 8
        row.alignment = .top
        for link in links { row.addArrangedSubview(ImageTile(link, side: Self.side)) }
        for (view, parent) in [(scroll as UIView, self as UIView), (row, scroll)] {
            view.translatesAutoresizingMaskIntoConstraints = false
            parent.addSubview(view)
        }
        NSLayoutConstraint.activate([
            scroll.leadingAnchor.constraint(equalTo: leadingAnchor), scroll.trailingAnchor.constraint(equalTo: trailingAnchor),
            scroll.topAnchor.constraint(equalTo: topAnchor), scroll.bottomAnchor.constraint(equalTo: bottomAnchor),
            row.leadingAnchor.constraint(equalTo: scroll.contentLayoutGuide.leadingAnchor), row.trailingAnchor.constraint(equalTo: scroll.contentLayoutGuide.trailingAnchor),
            row.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor), row.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor)
        ])
    }
    required init?(coder: NSCoder) { nil }
}

private final class ImageTile: UIButton {
    private let link: OnlineImage.Link
    private let side: CGFloat
    private let picture = UIImageView()
    private let caption = UILabel()
    private var width: NSLayoutConstraint!
    private var loading: Task<Void, Never>?
    private var failed = false
    /// 文件夹里的图片可能被改写，不进共用缓存。
    private var opened: OnlineImage.Picture?

    init(_ link: OnlineImage.Link, side: CGFloat) {
        self.link = link
        self.side = side
        super.init(frame: .zero)
        picture.backgroundColor = .tertiarySystemFill
        picture.tintColor = .tertiaryLabel
        picture.contentMode = .center
        picture.preferredSymbolConfiguration = .init(pointSize: 24)
        picture.image = icon("photo")
        picture.clipsToBounds = true
        picture.layer.cornerRadius = 12
        picture.layer.cornerCurve = .continuous
        caption.text = link.caption
        caption.font = .preferredFont(forTextStyle: .caption1)
        caption.adjustsFontForContentSizeCategory = true
        caption.textColor = .secondaryLabel
        for view in [picture, caption] { view.translatesAutoresizingMaskIntoConstraints = false; addSubview(view) }
        width = widthAnchor.constraint(equalToConstant: side)
        NSLayoutConstraint.activate([
            width, picture.leadingAnchor.constraint(equalTo: leadingAnchor), picture.trailingAnchor.constraint(equalTo: trailingAnchor),
            picture.topAnchor.constraint(equalTo: topAnchor), picture.heightAnchor.constraint(equalToConstant: side),
            caption.topAnchor.constraint(equalTo: picture.bottomAnchor, constant: 4),
            caption.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 2), caption.trailingAnchor.constraint(lessThanOrEqualTo: trailingAnchor),
            caption.bottomAnchor.constraint(equalTo: bottomAnchor)
        ])
        accessibilityLabel = link.caption.nilIfEmpty.map { "图片，\($0)" } ?? "图片"
        accessibilityHint = "全屏查看"
        addAction(touchAction { [weak self] _ in self?.open() }, for: .touchUpInside)
        if let known = OnlineImage.cached(link.url) { show(known) } else { load() }
    }
    required init?(coder: NSCoder) { nil }
    deinit { loading?.cancel() }

    private func load() {
        failed = false
        loading = Task { [weak self, link] in
            // 流式回复里地址可能还没写完，停顿后再请求。
            try? await Task.sleep(for: .milliseconds(400))
            guard !Task.isCancelled else { return }
            let result: OnlineImage.Picture?
            if let path = WorkFile.path(link.url) {
                guard let page = self?.hostPage as? ConversationPage else { return }
                result = if let data = await page.fileData(path, message: self?.messageText ?? "") { await OnlineImage.decode(data) } else { nil }
            } else { result = await OnlineImage.load(link.url) }
            guard !Task.isCancelled, let self else { return }
            if let result { show(result) } else {
                failed = true
                let local = WorkFile.path(link.url) != nil
                picture.image = icon(local ? "photo.badge.exclamationmark" : "safari")
                accessibilityHint = local ? "加载失败，点按重试" : "加载失败，点按用浏览器打开"
            }
        }
    }

    private var messageText: String {
        var view = superview
        while let current = view {
            if let cell = current as? Bubble { return cell.messageText }
            view = current.superview
        }
        return ""
    }

    private func show(_ result: OnlineImage.Picture) {
        opened = result
        picture.image = result.image
        picture.contentMode = .scaleAspectFill
        accessibilityHint = "全屏查看"
        let size = result.image.size
        width.constant = min(264, max(110, side * size.width / max(1, size.height)))
    }

    private func open() {
        // 地址可能是网页或要登录，交给浏览器。重新显示这条消息时会再试。
        if failed, WorkFile.path(link.url) == nil { UIApplication.shared.open(link.url); return }
        guard let result = opened ?? OnlineImage.cached(link.url) else {
            // 缓存可能已被系统回收，重新取一次。
            load()
            return
        }
        let name = OnlineImage.fileName(result, caption: link.caption)
        hostPage?.performTask { [weak self] in
            let page = try await Preview.make(result.data, name: name)
            guard let host = self?.hostPage, host.presentedViewController == nil else { return }
            host.present(page, animated: true)
        }
    }
}
