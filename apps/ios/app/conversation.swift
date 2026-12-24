import UIKit
import MapKit

private struct AmapCoordinate {
    let longitude: CLLocationDegrees
    let latitude: CLLocationDegrees
    var location: CLLocationCoordinate2D { CLLocationCoordinate2D(latitude: latitude, longitude: longitude) }
}

private struct AmapPlace {
    let id: String
    let name: String
    let address: String
    let detail: String
    let coordinate: AmapCoordinate?
    let photos: [URL]
}

private struct AmapForecast {
    let day: String
    let weather: String
    let temperature: String
}

private struct AmapToolModel {
    enum Kind { case place, route, weather }

    let kind: Kind
    let title: String
    let badge: String
    let places: [AmapPlace]
    let route: [AmapCoordinate]
    let origin: String
    let destination: String
    let distance: String
    let duration: String
    let weather: String
    let weatherPlace: String
    let forecasts: [AmapForecast]

    private static func object(_ value: Any?) -> Record? {
        if let value = value as? Record { return value }
        if let value = value as? NSDictionary {
            var result: Record = [:]
            value.forEach { key, value in
                if let key = key as? String { result[key] = value }
            }
            return result
        }
        return nil
    }

    private static func array(_ value: Any?) -> [Any] {
        if let value = value as? [Any] { return value }
        if let value = value as? NSArray { return value.map { $0 } }
        return []
    }

    private static func parse(_ value: Any?, depth: Int = 0) -> Any? {
        guard depth < 6, let value else { return value }
        guard let string = value as? String, let data = string.data(using: .utf8) else { return value }
        return (try? JSONSerialization.jsonObject(with: data, options: [.fragmentsAllowed])).map { parse($0, depth: depth + 1) } ?? value
    }

    private static func payload(_ value: Any?, depth: Int = 0) -> Record? {
        guard depth < 6 else { return nil }
        let value = parse(value, depth: depth)
        if let record = object(value) {
            if let text = record["text"], let nested = payload(text, depth: depth + 1) { return nested }
            if let data = record["data"], let nested = payload(data, depth: depth + 1) { return nested }
            if let content = record["content"], let nested = payload(content, depth: depth + 1) { return nested }
            if let structured = record["structuredContent"], let nested = payload(structured, depth: depth + 1) { return nested }
            return record
        }
        for item in array(value) {
            if let nested = payload(item, depth: depth + 1) { return nested }
        }
        return nil
    }

    private static func text(_ value: Any?) -> String {
        if let value = value as? String { return value.trimmed }
        if let value = value as? NSNumber { return value.stringValue }
        return ""
    }

    private static func first(_ values: Any?...) -> String { values.map(text).first { !$0.isEmpty } ?? "" }

    private static func number(_ value: Any?) -> Double? {
        if let value = value as? NSNumber { return value.doubleValue }
        return Double(text(value))
    }

    private static func coordinate(_ value: Any?) -> AmapCoordinate? {
        if let string = value as? String {
            let parts = string.split { ",;| \t".contains($0) }.compactMap { Double($0) }
            if parts.count >= 2 { return valid(AmapCoordinate(longitude: parts[0], latitude: parts[1])) }
        }
        guard let record = object(value) else { return nil }
        let longitude = number(record["lng"] ?? record["lon"] ?? record["longitude"])
        let latitude = number(record["lat"] ?? record["latitude"])
        guard let longitude, let latitude else { return nil }
        return valid(AmapCoordinate(longitude: longitude, latitude: latitude))
    }

    private static func valid(_ coordinate: AmapCoordinate) -> AmapCoordinate? {
        guard (70...140).contains(coordinate.longitude), (0...60).contains(coordinate.latitude) else { return nil }
        return coordinate
    }

    private static func findCoordinate(_ value: Any?, depth: Int = 0) -> AmapCoordinate? {
        guard depth < 6 else { return nil }
        if let coordinate = coordinate(value) { return coordinate }
        let parsed = parse(value, depth: depth)
        for key in ["location", "center", "origin", "destination", "coordinate", "polyline"] {
            if let found = findCoordinate(object(parsed)?[key], depth: depth + 1) { return found }
        }
        if let record = object(parsed) {
            for value in record.values {
                if let found = findCoordinate(value, depth: depth + 1) { return found }
            }
        } else {
            for value in array(parsed) {
                if let found = findCoordinate(value, depth: depth + 1) { return found }
            }
        }
        return nil
    }

    private static func photoURLs(_ value: Any?, depth: Int = 0) -> [URL] {
        guard depth < 5 else { return [] }
        if let string = value as? String, let url = URL(string: string.trimmed), url.scheme?.hasPrefix("http") == true { return [url] }
        if !array(value).isEmpty { return array(value).flatMap { photoURLs($0, depth: depth + 1) } }
        guard let record = object(value) else { return [] }
        let direct = ["url", "urlM", "urlL", "image", "imageUrl", "src", "originUrl"].compactMap { key -> URL? in
            let text = Self.text(record[key])
            guard let url = URL(string: text), !text.isEmpty, url.scheme?.hasPrefix("http") == true else { return nil }
            return url
        }
        let nested = ["photos", "photo", "images", "picture", "pictures", "business"].flatMap { photoURLs(record[$0], depth: depth + 1) }
        return Array(Set(direct + nested))
    }

    private static func formatDistance(_ value: Any?) -> String {
        guard let raw = number(value) else { return text(value) }
        return raw >= 1000 ? String(format: raw >= 10000 ? "%.0f 公里" : "%.1f 公里", raw / 1000) : String(format: "%.0f 米", raw)
    }

    private static func formatDuration(_ value: Any?) -> String {
        guard let raw = number(value) else { return text(value) }
        let minutes = Int((raw / 60).rounded())
        return minutes >= 60 ? "\(minutes / 60) 小时 \(minutes % 60) 分钟" : "\(minutes) 分钟"
    }

    static func supports(_ tool: Record) -> Bool {
        let name = tool.text("name")
        if name.hasPrefix("mcp_maps_") { return true }
        let result = payload(tool["result"]) ?? [:]
        return text(object(result["details"])?["toolName"]).hasPrefix("maps_")
    }

    init?(_ tool: Record) {
        guard Self.supports(tool) else { return nil }
        let name = tool.text("name")
        let raw = Self.payload(tool["result"]) ?? [:]
        let details = Self.object(raw["details"]) ?? raw
        let source = Self.payload(raw) ?? raw
        let toolName = Self.first(name, details["toolName"])

        if toolName.contains("weather") {
            let rows = Self.array(source["forecasts"] ?? source["casts"] ?? source["weather"]).compactMap { row -> AmapForecast? in
                let record = Self.object(row) ?? [:]
                let day = Self.first(record["date"], record["week"], record["day"])
                let weather = Self.first(record["dayweather"], record["weather"], record["dayWeather"])
                let temperature = Self.first(record["daytemp"], record["temperature"], record["nighttemp"])
                return day.isEmpty && weather.isEmpty && temperature.isEmpty ? nil : AmapForecast(day: day, weather: weather, temperature: temperature)
            }
            kind = .weather; title = "天气概览"; badge = Self.first(source["city"], source["province"])
            places = []; route = []; origin = ""; destination = ""; distance = ""; duration = ""
            weather = Self.first(source["weather"], source["temperature"], source["report"])
            weatherPlace = Self.first(source["city"], source["province"], source["adcode"])
            forecasts = Array(rows.prefix(5)); return
        }

        if toolName.contains("direction_") || toolName.contains("distance") {
            let routeSource = Self.object(source["route"]) ?? source
            let paths = Self.array(routeSource["paths"] ?? routeSource["transits"] ?? source["paths"])
            let firstPath = Self.object(paths.first) ?? routeSource
            let originPair = Self.coordinate(routeSource["origin"] ?? source["origin"] ?? Self.object(tool["args"])?["origin"])
            let destinationPair = Self.coordinate(routeSource["destination"] ?? source["destination"] ?? Self.object(tool["args"])?["destination"])
            let polyline = Self.first(firstPath["polyline"], routeSource["polyline"])
            let polylinePoints = polyline.split { ";|".contains($0) }.compactMap { Self.coordinate(String($0)) }
            let points = polylinePoints.count >= 2 ? polylinePoints : [originPair, destinationPair].compactMap { $0 }
            kind = .route; title = "路线规划"
            badge = toolName.contains("transit") ? "公共交通" : toolName.contains("walking") ? "步行" : toolName.contains("bicycling") ? "骑行" : "驾车"
            places = []; route = points
            origin = Self.first(routeSource["origin"], source["origin"], Self.object(tool["args"])?["origin"]).nilIfEmpty ?? "起点"
            destination = Self.first(routeSource["destination"], source["destination"], Self.object(tool["args"])?["destination"]).nilIfEmpty ?? "终点"
            distance = Self.formatDistance(firstPath["distance"] ?? routeSource["distance"])
            duration = Self.formatDuration(firstPath["duration"] ?? routeSource["duration"])
            weather = ""; weatherPlace = ""; forecasts = []; return
        }

        let rows = Self.array(source["pois"] ?? source["results"] ?? source["data"])
        let detail = Self.object(source["poi"]) ?? ((source["name"] != nil || source["formatted_address"] != nil || source["location"] != nil) ? source : nil)
        let sourceRows = rows.isEmpty ? (detail.map { [$0] } ?? []) : rows
        places = Array(sourceRows.enumerated().prefix(8)).map { index, value in
            let row = Self.object(value) ?? [:]
            let location = Self.coordinate(row["location"] ?? row["coordinate"] ?? row)
            return AmapPlace(id: Self.first(row["id"]).nilIfEmpty ?? String(index),
                             name: Self.first(row["name"], row["title"], row["address"]).nilIfEmpty ?? "地点",
                             address: Self.first(row["address"], row["formatted_address"], row["pname"], row["city"]),
                             detail: Self.first(row["type"], row["tel"], row["business_area"], row["category"]),
                             coordinate: location, photos: Self.photoURLs(row))
        }
        kind = .place; title = places.count > 1 ? "地点推荐" : (toolName.contains("geocode") ? "地址解析" : "地点详情")
        badge = places.isEmpty ? "已定位" : "\(places.count) 个结果"
        route = []; origin = ""; destination = ""; distance = ""; duration = ""
        weather = ""; weatherPlace = ""; forecasts = []
    }
}

private final class AmapAnnotation: NSObject, MKAnnotation {
    let index: Int
    let titleText: String
    let coordinate: CLLocationCoordinate2D
    var title: String? { titleText }
    init(index: Int, title: String, coordinate: CLLocationCoordinate2D) {
        self.index = index; self.titleText = title; self.coordinate = coordinate
    }
}

private enum AmapImageLoader {
    private static let cache: NSCache<NSURL, UIImage> = {
        let cache = NSCache<NSURL, UIImage>()
        cache.countLimit = 80
        cache.totalCostLimit = 24 * 1024 * 1024
        return cache
    }()
    private static let session: URLSession = {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.urlCache = URLCache(memoryCapacity: 24 * 1024 * 1024, diskCapacity: 0, diskPath: nil)
        configuration.requestCachePolicy = .reloadIgnoringLocalCacheData
        configuration.timeoutIntervalForRequest = 15
        configuration.timeoutIntervalForResource = 30
        return URLSession(configuration: configuration)
    }()

    static func load(_ url: URL, completion: @escaping (UIImage) -> Void) -> URLSessionDataTask? {
        let key = url as NSURL
        if let image = cache.object(forKey: key) {
            DispatchQueue.main.async { completion(image) }
            return nil
        }
        var request = URLRequest(url: url)
        // 首次展示直接向高德图片地址请求，缓存只保存在内存，避免给会话目录写入图片文件。
        request.cachePolicy = .reloadIgnoringLocalCacheData
        let task = session.dataTask(with: request) { data, response, _ in
            guard let data, let response = response as? HTTPURLResponse,
                  (200...299).contains(response.statusCode), let image = UIImage(data: data) else { return }
            cache.setObject(image, forKey: key, cost: data.count)
            DispatchQueue.main.async { completion(image) }
        }
        task.resume()
        return task
    }
}

private final class AmapToolCard: UIView, MKMapViewDelegate {
    private let model: AmapToolModel
    private let stack = UIStackView()
    private let map = MKMapView()
    private let focus = UILabel()
    private let rail = UIScrollView()
    private let railStack = UIStackView()
    private var cards: [UIButton] = []
    private var images: [UIImageView] = []
    private var selected = 0
    private var imageTasks: [URLSessionDataTask] = []

    init?(tool: Record) {
        guard let model = AmapToolModel(tool) else { return nil }
        self.model = model
        super.init(frame: .zero)
        setup()
    }
    required init?(coder: NSCoder) { nil }
    deinit { imageTasks.forEach { $0.cancel() } }

    private func setup() {
        backgroundColor = .secondarySystemBackground
        layer.cornerRadius = 16
        clipsToBounds = true
        stack.axis = .vertical; stack.spacing = 10; stack.isLayoutMarginsRelativeArrangement = true
        stack.directionalLayoutMargins = .init(top: 14, leading: 14, bottom: 14, trailing: 14)
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: leadingAnchor), stack.trailingAnchor.constraint(equalTo: trailingAnchor),
            stack.topAnchor.constraint(equalTo: topAnchor), stack.bottomAnchor.constraint(equalTo: bottomAnchor)
        ])
        let header = UIStackView(); header.alignment = .center; header.spacing = 8
        let symbol = UIImageView(image: UIImage(systemName: model.kind == .route ? "point.topleft.down.to.point.bottomright.curvepath" : model.kind == .weather ? "cloud.sun" : "mappin.and.ellipse"))
        symbol.tintColor = .systemBlue; symbol.setContentHuggingPriority(.required, for: .horizontal)
        let title = UILabel(); title.text = model.title; title.font = .preferredFont(forTextStyle: .headline); title.adjustsFontForContentSizeCategory = true
        let badge = UILabel(); badge.text = model.badge; badge.textColor = .secondaryLabel; badge.font = .preferredFont(forTextStyle: .caption1); badge.textAlignment = .right
        header.addArrangedSubview(symbol); header.addArrangedSubview(title); header.addArrangedSubview(UIView()); header.addArrangedSubview(badge)
        stack.addArrangedSubview(header)
        switch model.kind {
        case .place: setupPlaces()
        case .route: setupRoute()
        case .weather: setupWeather()
        }
    }

    private func setupMap(_ coordinates: [AmapCoordinate], indices: [Int]? = nil) {
        guard !coordinates.isEmpty else { return }
        map.delegate = self; map.mapType = .standard; map.showsCompass = true; map.showsScale = true
        map.isRotateEnabled = false; map.isPitchEnabled = false; map.layer.cornerRadius = 14; map.clipsToBounds = true
        map.heightAnchor.constraint(equalToConstant: 220).isActive = true
        stack.addArrangedSubview(map)
        let annotations = coordinates.enumerated().map { offset, coordinate in
            let index = indices.flatMap { $0.indices.contains(offset) ? $0[offset] : nil } ?? offset
            let title = model.kind == .route ? (offset == 0 ? "起点" : (offset == coordinates.count - 1 ? "终点" : "地点 \(offset + 1)")) : "地点 \(index + 1)"
            return AmapAnnotation(index: index, title: title, coordinate: coordinate.location)
        }
        map.addAnnotations(annotations)
        if model.kind == .route, coordinates.count >= 2 {
            var values = coordinates.map(\.location)
            map.addOverlay(MKPolyline(coordinates: &values, count: values.count))
        }
        map.showAnnotations(annotations, animated: false)
    }

    private func setupPlaces() {
        let mapped = model.places.enumerated().compactMap { index, place in place.coordinate.map { (index: index, coordinate: $0) } }
        setupMap(mapped.map(\.coordinate), indices: mapped.map(\.index))
        let coordinates = mapped.map(\.coordinate)
        if coordinates.isEmpty {
            let empty = UILabel(); empty.text = "暂无可定位坐标"; empty.textColor = .secondaryLabel; empty.textAlignment = .center; empty.heightAnchor.constraint(equalToConstant: 54).isActive = true; stack.addArrangedSubview(empty)
        }
        focus.numberOfLines = 2; focus.font = .preferredFont(forTextStyle: .subheadline); focus.adjustsFontForContentSizeCategory = true; focus.textColor = .label
        stack.addArrangedSubview(focus)
        if !model.places.isEmpty {
            let label = UILabel(); label.text = model.places.contains { !$0.photos.isEmpty } ? "店铺图片" : "地点"; label.font = .preferredFont(forTextStyle: .caption1); label.textColor = .secondaryLabel; stack.addArrangedSubview(label)
            rail.showsHorizontalScrollIndicator = false; rail.alwaysBounceHorizontal = true; rail.heightAnchor.constraint(equalToConstant: 148).isActive = true
            railStack.axis = .horizontal; railStack.spacing = 10; railStack.translatesAutoresizingMaskIntoConstraints = false; rail.addSubview(railStack)
            NSLayoutConstraint.activate([railStack.leadingAnchor.constraint(equalTo: rail.contentLayoutGuide.leadingAnchor), railStack.trailingAnchor.constraint(equalTo: rail.contentLayoutGuide.trailingAnchor), railStack.topAnchor.constraint(equalTo: rail.contentLayoutGuide.topAnchor), railStack.bottomAnchor.constraint(equalTo: rail.contentLayoutGuide.bottomAnchor), railStack.heightAnchor.constraint(equalTo: rail.frameLayoutGuide.heightAnchor)])
            stack.addArrangedSubview(rail)
            for (index, place) in model.places.enumerated() { addPlaceCard(place, index: index) }
            selectPlace(0, animated: false)
        }
    }

    private func addPlaceCard(_ place: AmapPlace, index: Int) {
        let button = UIButton(type: .system); button.backgroundColor = .tertiarySystemBackground; button.layer.cornerRadius = 12; button.clipsToBounds = true
        button.accessibilityLabel = [place.name, place.address].filter { !$0.isEmpty }.joined(separator: "，"); button.accessibilityHint = "点击将地图移动到此地点"
        button.addAction(UIAction { [weak self] _ in self?.selectPlace(index, animated: true) }, for: .touchUpInside)
        button.translatesAutoresizingMaskIntoConstraints = false; button.widthAnchor.constraint(equalToConstant: 156).isActive = true
        let image = UIImageView(image: UIImage(systemName: "photo")); image.tintColor = .secondaryLabel; image.contentMode = .scaleAspectFill; image.backgroundColor = .systemGray5; image.clipsToBounds = true; image.translatesAutoresizingMaskIntoConstraints = false
        let title = UILabel(); title.text = place.name; title.font = .preferredFont(forTextStyle: .footnote); title.numberOfLines = 2; title.adjustsFontForContentSizeCategory = true; title.translatesAutoresizingMaskIntoConstraints = false
        let address = UILabel(); address.text = place.address; address.font = .preferredFont(forTextStyle: .caption1); address.textColor = .secondaryLabel; address.numberOfLines = 2; address.translatesAutoresizingMaskIntoConstraints = false
        button.addSubview(image); button.addSubview(title); button.addSubview(address)
        NSLayoutConstraint.activate([image.leadingAnchor.constraint(equalTo: button.leadingAnchor), image.trailingAnchor.constraint(equalTo: button.trailingAnchor), image.topAnchor.constraint(equalTo: button.topAnchor), image.heightAnchor.constraint(equalToConstant: 78), title.leadingAnchor.constraint(equalTo: button.leadingAnchor, constant: 8), title.trailingAnchor.constraint(equalTo: button.trailingAnchor, constant: -8), title.topAnchor.constraint(equalTo: image.bottomAnchor, constant: 6), address.leadingAnchor.constraint(equalTo: title.leadingAnchor), address.trailingAnchor.constraint(equalTo: title.trailingAnchor), address.topAnchor.constraint(equalTo: title.bottomAnchor, constant: 2), address.bottomAnchor.constraint(lessThanOrEqualTo: button.bottomAnchor, constant: -6)])
        railStack.addArrangedSubview(button); cards.append(button); images.append(image)
        guard let url = place.photos.first else { return }
        if let task = AmapImageLoader.load(url, completion: { [weak image] loaded in image?.image = loaded }) {
            imageTasks.append(task)
        }
    }

    private func selectPlace(_ index: Int, animated: Bool) {
        guard model.places.indices.contains(index) else { return }
        selected = index
        let place = model.places[index]
        focus.text = ["\(index + 1)  ·  \(place.name)", place.address].filter { !$0.isEmpty }.joined(separator: "\n")
        for (offset, card) in cards.enumerated() { card.layer.borderWidth = offset == index ? 2 : 0; card.layer.borderColor = UIColor.systemBlue.cgColor }
        if let coordinate = place.coordinate {
            map.setCenter(coordinate.location, animated: animated)
            if let annotation = map.annotations.compactMap({ $0 as? AmapAnnotation }).first(where: { $0.index == index }) { map.selectAnnotation(annotation, animated: animated) }
        }
    }

    private func setupRoute() {
        setupMap(model.route)
        let summary = UIStackView(); summary.spacing = 8; summary.alignment = .center
        let origin = UILabel(); origin.text = "●  \(model.origin)"; origin.textColor = .systemGreen; origin.numberOfLines = 1
        let arrow = UILabel(); arrow.text = "→"; arrow.textColor = .secondaryLabel
        let destination = UILabel(); destination.text = "●  \(model.destination)"; destination.textColor = .systemRed; destination.numberOfLines = 1
        summary.addArrangedSubview(origin); summary.addArrangedSubview(arrow); summary.addArrangedSubview(destination); stack.addArrangedSubview(summary)
        let stats = UIStackView(); stats.spacing = 8
        for (value, label) in [(model.distance, "距离"), (model.duration, "预计用时")] where !value.isEmpty {
            let pill = UIStackView(); pill.axis = .vertical; pill.spacing = 2; pill.isLayoutMarginsRelativeArrangement = true; pill.directionalLayoutMargins = .init(top: 8, leading: 10, bottom: 8, trailing: 10); pill.backgroundColor = .tertiarySystemBackground; pill.layer.cornerRadius = 11
            let valueLabel = UILabel(); valueLabel.text = value; valueLabel.font = .preferredFont(forTextStyle: .headline); let labelView = UILabel(); labelView.text = label; labelView.font = .preferredFont(forTextStyle: .caption1); labelView.textColor = .secondaryLabel; pill.addArrangedSubview(valueLabel); pill.addArrangedSubview(labelView); stats.addArrangedSubview(pill)
        }
        stack.addArrangedSubview(stats)
    }

    private func setupWeather() {
        let current = UILabel(); current.text = [model.weather, model.weatherPlace].filter { !$0.isEmpty }.joined(separator: " · "); current.font = .preferredFont(forTextStyle: .title3); current.adjustsFontForContentSizeCategory = true; stack.addArrangedSubview(current)
        guard !model.forecasts.isEmpty else { return }
        rail.showsHorizontalScrollIndicator = false; rail.alwaysBounceHorizontal = true; rail.heightAnchor.constraint(equalToConstant: 96).isActive = true; railStack.axis = .horizontal; railStack.spacing = 8; railStack.translatesAutoresizingMaskIntoConstraints = false; rail.addSubview(railStack)
        NSLayoutConstraint.activate([railStack.leadingAnchor.constraint(equalTo: rail.contentLayoutGuide.leadingAnchor), railStack.trailingAnchor.constraint(equalTo: rail.contentLayoutGuide.trailingAnchor), railStack.topAnchor.constraint(equalTo: rail.contentLayoutGuide.topAnchor), railStack.bottomAnchor.constraint(equalTo: rail.contentLayoutGuide.bottomAnchor), railStack.heightAnchor.constraint(equalTo: rail.frameLayoutGuide.heightAnchor)])
        stack.addArrangedSubview(rail)
        for forecast in model.forecasts {
            let card = UIStackView(); card.axis = .vertical; card.spacing = 3; card.isLayoutMarginsRelativeArrangement = true; card.directionalLayoutMargins = .init(top: 8, leading: 10, bottom: 8, trailing: 10); card.backgroundColor = .tertiarySystemBackground; card.layer.cornerRadius = 11; card.widthAnchor.constraint(equalToConstant: 126).isActive = true
            let day = UILabel(); day.text = forecast.day; day.font = .preferredFont(forTextStyle: .caption1); let weather = UILabel(); weather.text = forecast.weather; weather.font = .preferredFont(forTextStyle: .footnote); let temperature = UILabel(); temperature.text = forecast.temperature; temperature.font = .preferredFont(forTextStyle: .caption1); temperature.textColor = .secondaryLabel; card.addArrangedSubview(day); card.addArrangedSubview(weather); card.addArrangedSubview(temperature); railStack.addArrangedSubview(card)
        }
    }

    func mapView(_ mapView: MKMapView, viewFor annotation: MKAnnotation) -> MKAnnotationView? {
        guard let annotation = annotation as? AmapAnnotation else { return nil }
        let view = MKMarkerAnnotationView(annotation: annotation, reuseIdentifier: "amap-marker")
        view.canShowCallout = true; view.glyphText = model.kind == .route ? (annotation.index == 0 ? "起" : "终") : "\(annotation.index + 1)"; view.markerTintColor = model.kind == .route && annotation.index == model.route.count - 1 ? .systemRed : .systemBlue
        return view
    }

    func mapView(_ mapView: MKMapView, didSelect annotationView: MKAnnotationView) {
        guard model.kind == .place, let annotation = annotationView.annotation as? AmapAnnotation else { return }
        selectPlace(annotation.index, animated: true)
    }

    func mapView(_ mapView: MKMapView, rendererFor overlay: MKOverlay) -> MKOverlayRenderer {
        guard let polyline = overlay as? MKPolyline else { return MKOverlayRenderer(overlay: overlay) }
        let renderer = MKPolylineRenderer(polyline: polyline); renderer.strokeColor = .systemBlue; renderer.lineWidth = 5; renderer.lineJoin = .round; renderer.lineCap = .round; return renderer
    }
}

struct Line {
    enum Removal: Equatable {
        case entry(String)
        case reply(String)
    }
    var calls: [Record] = []
    var removal: Removal?
    var kernel: String?
    var id: String
    var role: String
    var name: String
    var text: String
    var note: String
    var question: Record?
    var file: Record?
    var reference: String?
    var avatar: String?

    init(_ text: String, role: String = "assistant", name: String = "", id: String = UUID().uuidString,
         note: String = "", question: Record? = nil, file: Record? = nil, reference: String? = nil, avatar: String? = nil) {
        self.text = text
        self.role = role
        self.name = name
        self.id = id
        self.note = note
        self.question = question
        self.file = file
        self.reference = reference
        self.avatar = avatar
    }

    static func history(_ messages: [Record], portraits: [String: String] = [:]) -> [Line] {
        messages.flatMap { message -> [Line] in
            let group = message.object("groupMessage")
            let speaker = message.object("memberSpeaker")
            let reply = group.object("replyTo")
            let role = message.text("role", "assistant")
            var text = message.text("content", message.text("text"))
            let parts = message.rows("parts")
            if text.isEmpty {
                text = (parts + message.rows("content")).filter { $0.text("type") == "text" }
                    .map { $0.text("content", $0.text("text")) }.joined(separator: "\n")
            }
            var result: [Line] = []
            let id = message.text("entryId", message.text("id", UUID().uuidString))
            if !text.isEmpty {
                let kernelName = ["codex": "Codex", "codexCoda": "Codex · Coda 模型", "agy": "Antigravity"][message.text("kernel")]
                result.append(Line(text, role: role, name: speaker.text("name", message.text("name", kernelName ?? "")),
                                   id: id, note: reply.text("preview", reply.text("text")),
                                   reference: reply.text("id").nilIfEmpty,
                                   avatar: portraits[speaker.text("file")] ?? speaker.text("avatar").nilIfEmpty))
                result[result.count - 1].kernel = message.text("kernel").nilIfEmpty
            }
            var consecutive = false
            for (index, part) in parts.enumerated() {
                guard part.text("type") == "tool" else { consecutive = false; continue }
                let tool = part.object("tool")
                let q = tool.object("question")
                if !q.isEmpty && !q.flag("answered") && tool.text("status") == "running" {
                    consecutive = false
                    result.append(.prompt(q))
                } else if !tool.text("name").isEmpty {
                    let title = toolTitle(tool)
                    let status = tool.text("status")
                    if status == "success", q.isEmpty, consecutive, let last = result.last,
                       last.name == tool.text("name"), last.text == title {
                        result[result.count - 1].calls.append(tool)
                    } else {
                        consecutive = status == "success" && q.isEmpty
                        let callId = tool.text("id", part.text("id", String(index)))
                        var row = Line(title, role: "tool", name: tool.text("name"), id: "\(id):tool:\(callId)", note: status)
                        row.calls = [tool]
                        result.append(row)
                    }
                } else {
                    consecutive = false
                }
            }
            for (index, file) in message.rows("attachments").enumerated() {
                result.append(Line(file.text("name", "附件"), role: "file", id: "\(id):file:\(index)", file: file))
            }
            if let error = message.text("error").nilIfEmpty { result.append(Line(error, role: "error")) }
            if let entry = message.text("entryId").nilIfEmpty, ["user", "assistant"].contains(role),
               message["report"] == nil, !message.flag("statusReply") {
                var target = Removal.entry(entry)
                if role == "assistant", group.isEmpty, let reply = message.text("replyTo").nilIfEmpty {
                    target = .reply(reply)
                }
                for i in result.indices where !["question", "tool"].contains(result[i].role) {
                    result[i].removal = target
                }
            }
            return result
        }
    }

    static func prompt(_ q: Record) -> Line {
        let title = q.text("title", q.flag("permission") ? "需要授权" : "需要回答")
        let note = q.text("memberName")
        return Line(q.text("question", q.text("message", title)), role: "question", name: title,
                    id: q.text("callId", UUID().uuidString), note: note, question: q)
    }
}

private extension Line {
    var markdownSource: String? {
        guard question == nil, file == nil, !text.isEmpty,
              ["user", "assistant", "text", "member"].contains(role) else { return nil }
        return text
    }
}

private func toolTitle(_ tool: Record) -> String {
    let name = tool.text("name")
    let title = tool.text("title", name)
    guard title == name else { return title }
    return ["web_fetch": "读取网页", "web_search": "搜索网页", "read": "读取文件",
            "write": "写入文件", "edit": "编辑文件", "ls": "列出目录",
            "grep": "搜索内容", "glob": "查找文件", "bash": "运行命令"][name] ?? name
}

private final class ToolValue: UITextView {
    private var measuredWidth: CGFloat = 0
    private lazy var height = heightAnchor.constraint(equalToConstant: 22)

    private static func formatted(_ value: Any) -> String? {
        guard let data = try? JSONSerialization.data(withJSONObject: value, options: [
            .prettyPrinted, .sortedKeys, .withoutEscapingSlashes, .fragmentsAllowed
        ]) else { return nil }
        return String(decoding: data, as: UTF8.self)
    }

    private static func resultText(_ text: String, tool: String) -> String {
        // 网页读取在正文前附加来源、状态和外部内容提示，原样保留这部分。
        var start = text.startIndex
        if tool == "web_fetch", text.hasPrefix("URL: "), let separator = text.range(of: "\n\n") {
            start = separator.upperBound
        }
        let body = text[start...]
        guard let first = body.first(where: { !$0.isWhitespace }), first == "{" || first == "[",
              let object = try? JSONSerialization.jsonObject(with: Data(body.utf8)),
              let pretty = formatted(object) else { return text }
        return String(text[..<start]) + pretty
    }

    init(_ value: Any?, resultTool: String?) {
        super.init(frame: .zero, textContainer: nil)
        isEditable = false
        backgroundColor = .clear
        textContainerInset = .zero
        textContainer.lineFragmentPadding = 0
        font = UIFontMetrics(forTextStyle: .footnote).scaledFont(for: .monospacedSystemFont(ofSize: 13, weight: .regular))
        adjustsFontForContentSizeCategory = true
        if let string = value as? String {
            let content = resultTool.map { Self.resultText(string, tool: $0) } ?? string
            text = content.isEmpty ? "\"\"" : content
        } else if let value, let pretty = Self.formatted(value) {
            text = pretty
        } else {
            text = "未提供"
            textColor = .secondaryLabel
        }
    }
    required init?(coder: NSCoder) { nil }

    func measure(_ width: CGFloat) {
        guard width > 0, measuredWidth != width else { return }
        measuredWidth = width
        let fit = ceil(sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude)).height)
        height.constant = min(220, fit)
        height.priority = UILayoutPriority(999)
        height.isActive = true
        isScrollEnabled = fit > 220
    }
}

private final class ToolStatusCell: UITableViewCell {
    private let icon = UIImageView()
    private let title = UILabel()
    private let arrow = UIImageView()
    private let header = UIButton(type: .custom)
    private let stack = UIStackView()
    var toggle: (() -> Void)?
    private var values: [ToolValue] = []
    private var amapCard: AmapToolCard?

    override func systemLayoutSizeFitting(_ targetSize: CGSize, withHorizontalFittingPriority horizontal: UILayoutPriority,
                                         verticalFittingPriority vertical: UILayoutPriority) -> CGSize {
        // 两侧各留 16 点，卡片内再留 14 点。
        for value in values { value.measure(targetSize.width - 60) }
        return super.systemLayoutSizeFitting(targetSize, withHorizontalFittingPriority: horizontal, verticalFittingPriority: vertical)
    }

    override init(style: UITableViewCell.CellStyle, reuseIdentifier: String?) {
        super.init(style: style, reuseIdentifier: reuseIdentifier)
        backgroundColor = .clear
        selectionStyle = .none
        title.font = .preferredFont(forTextStyle: .footnote)
        title.adjustsFontForContentSizeCategory = true
        title.numberOfLines = 0
        title.textColor = .secondaryLabel
        arrow.tintColor = .secondaryLabel
        for image in [icon, arrow] {
            image.preferredSymbolConfiguration = .init(textStyle: .footnote)
            image.adjustsImageSizeForAccessibilityContentSizeCategory = true
            image.setContentCompressionResistancePriority(.required, for: .horizontal)
        }
        let summary = UIStackView(arrangedSubviews: [icon, title, arrow])
        summary.alignment = .center
        summary.spacing = 6
        summary.isUserInteractionEnabled = false
        summary.translatesAutoresizingMaskIntoConstraints = false
        header.addSubview(summary)
        header.addAction(touchAction { [weak self] _ in self?.toggle?() }, for: .touchUpInside)
        stack.axis = .vertical
        stack.spacing = 8
        stack.addArrangedSubview(header)
        stack.translatesAutoresizingMaskIntoConstraints = false
        contentView.addSubview(stack)
        NSLayoutConstraint.activate([
            summary.centerXAnchor.constraint(equalTo: header.centerXAnchor),
            summary.leadingAnchor.constraint(greaterThanOrEqualTo: header.leadingAnchor),
            summary.topAnchor.constraint(equalTo: header.topAnchor, constant: 6),
            summary.bottomAnchor.constraint(equalTo: header.bottomAnchor, constant: -6),
            header.heightAnchor.constraint(greaterThanOrEqualToConstant: 44),
            stack.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 16),
            stack.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -16),
            stack.topAnchor.constraint(equalTo: contentView.topAnchor),
            stack.bottomAnchor.constraint(equalTo: contentView.bottomAnchor, constant: -4)
        ])
    }
    required init?(coder: NSCoder) { nil }

    func apply(_ line: Line, expanded: Bool) {
        let (symbol, color, status): (String, UIColor, String) = switch line.note {
        case "success": ("checkmark.circle.fill", .systemGreen, "已完成")
        case "running": ("clock", .systemBlue, "进行中")
        case "error": ("exclamationmark.circle.fill", .systemRed, "失败")
        case "interrupted": ("stop.circle", .secondaryLabel, "已中断")
        default: ("wrench", .secondaryLabel, "工具调用")
        }
        icon.image = UIImage(systemName: symbol)
        icon.tintColor = color
        let count = line.calls.count > 1 ? " \(line.calls.count) 次" : ""
        title.text = "\(line.text)\(count) · \(status)"
        arrow.image = UIImage(systemName: expanded ? "chevron.up" : "chevron.down")
        header.accessibilityLabel = title.text
        header.accessibilityValue = expanded ? "已展开" : "已折叠"
        header.accessibilityHint = expanded ? "收起调用详情" : "展开调用参数和返回结果"
        values.removeAll()
        for view in stack.arrangedSubviews.dropFirst() { view.removeFromSuperview() }
        amapCard = nil
        if let call = line.calls.last, let card = AmapToolCard(tool: call) {
            amapCard = card
            stack.addArrangedSubview(card)
        }
        guard expanded else { return }
        for (index, call) in line.calls.enumerated() {
            let card = UIStackView()
            card.axis = .vertical
            card.spacing = 6
            card.isLayoutMarginsRelativeArrangement = true
            card.directionalLayoutMargins = .init(top: 12, leading: 14, bottom: 12, trailing: 14)
            card.backgroundColor = .secondarySystemBackground
            card.layer.cornerRadius = 16
            let heading = UILabel()
            heading.font = .preferredFont(forTextStyle: .subheadline)
            heading.adjustsFontForContentSizeCategory = true
            heading.numberOfLines = 0
            heading.text = "第 \(index + 1) 次 · \(line.name)"
            heading.accessibilityTraits = .header
            card.addArrangedSubview(heading)
            for (key, caption) in [("args", "调用参数"), ("result", "返回结果")] {
                let label = UILabel()
                label.font = .preferredFont(forTextStyle: .caption1)
                label.adjustsFontForContentSizeCategory = true
                label.textColor = .secondaryLabel
                label.text = caption
                card.addArrangedSubview(label)
                let value = ToolValue(call[key], resultTool: key == "result" ? line.name : nil)
                values.append(value)
                card.addArrangedSubview(value)
            }
            stack.addArrangedSubview(card)
        }
    }
}

private final class Bubble: UITableViewCell, UITextViewDelegate {
    var removeMessage: (() -> Void)? { didSet { updateMenu() } }
    var showReference: (() -> Void)?
    private var source: String?
    private var messageID: String?

    private func updateMenu() {
        var actions: [UIAccessibilityCustomAction] = []
        if let source {
            actions.append(UIAccessibilityCustomAction(name: "复制 Markdown") { _ in Self.copyMarkdown(source); return true })
        }
        if let removeMessage {
            actions.append(UIAccessibilityCustomAction(name: "删除消息") { _ in removeMessage(); return true })
        }
        accessibilityCustomActions = actions
        body.setActions(actions)
    }

    static func copyMarkdown(_ text: String) {
        UIPasteboard.general.string = text
        TouchFeedback.play(.success)
        UIAccessibility.post(notification: .announcement, argument: "Markdown 已复制")
    }

    static func actions(source: String?, remove: (() -> Void)?) -> [UIMenuElement] {
        var actions: [UIMenuElement] = []
        if let source {
            actions.append(UIAction(title: "复制 Markdown", image: icon("doc.on.doc")) { _ in copyMarkdown(source) })
        }
        if let remove {
            actions.append(UIAction(title: "删除消息", image: icon("trash"), attributes: .destructive) { _ in remove() })
        }
        return actions
    }

    func textView(_ textView: UITextView, editMenuForTextIn range: NSRange, suggestedActions: [UIMenuElement]) -> UIMenu? {
        let extra = Self.actions(source: source, remove: removeMessage)
        return extra.isEmpty ? nil : UIMenu(children: suggestedActions + extra)
    }

    @objc private func locateReference() { showReference?() }

    private let body = MarkdownBody()
    private let permissionButton = UIButton()
    var reviewPermission: (() -> Void)?
    private let label = UILabel()
    private let note = UILabel()
    private let badge = UIImageView()
    private var portraitId: String?
    private let stack = UIStackView()
    private let glass = UIVisualEffectView()
    private var leading: NSLayoutConstraint!
    private var trailing: NSLayoutConstraint!
    private var fit: NSLayoutConstraint!
    private var textHeight: NSLayoutConstraint!
    private var idealWidth: CGFloat = 48
    private var position: Bool?
    private var rendered: String?
    private var fontSize: CGFloat = 0

    override init(style: UITableViewCell.CellStyle, reuseIdentifier: String?) {
        super.init(style: style, reuseIdentifier: reuseIdentifier)
        backgroundColor = .clear
        selectionStyle = .none
        for item in [label, note] {
            item.font = .preferredFont(forTextStyle: .footnote)
            item.textColor = .secondaryLabel
            item.numberOfLines = 2
            item.adjustsFontForContentSizeCategory = true
        }
        note.addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(locateReference)))
        stack.axis = .vertical
        stack.spacing = 4
        stack.addArrangedSubview(label)
        stack.addArrangedSubview(note)
        stack.addArrangedSubview(body)
        var permissionStyle = UIButton.Configuration.filled()
        permissionStyle.title = "允许…"
        permissionStyle.cornerStyle = .capsule
        permissionStyle.buttonSize = .large
        permissionStyle.titleLineBreakMode = .byWordWrapping
        permissionButton.configuration = permissionStyle
        permissionButton.accessibilityHint = "打开授权选项，可选择允许或拒绝"
        permissionButton.addAction(UIAction { [weak self] _ in self?.reviewPermission?() }, for: .touchUpInside)
        stack.setCustomSpacing(12, after: body)
        stack.addArrangedSubview(permissionButton)
        badge.contentMode = .scaleAspectFill
        badge.layer.cornerRadius = 15
        badge.clipsToBounds = true
        for item in [glass, badge, stack] { item.translatesAutoresizingMaskIntoConstraints = false }
        contentView.addSubview(glass)
        contentView.addSubview(badge)
        glass.contentView.addSubview(stack)
        leading = glass.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 52)
        trailing = glass.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -16)
        fit = glass.widthAnchor.constraint(equalToConstant: 46)
        fit.priority = UILayoutPriority(999)
        textHeight = body.heightAnchor.constraint(equalToConstant: 22)
        textHeight.priority = UILayoutPriority(999)
        let bottom = glass.bottomAnchor.constraint(equalTo: contentView.bottomAnchor, constant: -6)
        bottom.priority = UILayoutPriority(999)
        NSLayoutConstraint.activate([
            glass.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 6), bottom,
            fit, textHeight, glass.widthAnchor.constraint(lessThanOrEqualToConstant: 620),
            glass.widthAnchor.constraint(lessThanOrEqualTo: contentView.widthAnchor, multiplier: 0.78),
            glass.trailingAnchor.constraint(lessThanOrEqualTo: contentView.trailingAnchor, constant: -12),
            badge.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 14),
            badge.bottomAnchor.constraint(equalTo: glass.bottomAnchor, constant: -1),
            badge.widthAnchor.constraint(equalToConstant: 30), badge.heightAnchor.constraint(equalToConstant: 30),
            stack.leadingAnchor.constraint(equalTo: glass.contentView.leadingAnchor, constant: 14),
            stack.trailingAnchor.constraint(equalTo: glass.contentView.trailingAnchor, constant: -14),
            stack.topAnchor.constraint(equalTo: glass.contentView.topAnchor, constant: 10),
            stack.bottomAnchor.constraint(equalTo: glass.contentView.bottomAnchor, constant: -10),
        ])
    }
    required init?(coder: NSCoder) { nil }

    func apply(_ line: Line, defaultAvatar: String, portraits: BotPortraits?, restriction: String?) {
        let mine = line.role == "user"
        let action = (line.question != nil && restriction == nil) || line.file != nil
        let secondary = line.role == "thinking"
        let error = line.role == "error"
        if position != mine {
            position = mine
            leading.isActive = false
            trailing.isActive = false
            (mine ? trailing : leading).isActive = true
            let effect = UIGlassEffect(style: .regular)
            if mine { effect.tintColor = UIColor(red: 0.008, green: 0.395, blue: 0.89, alpha: 0.96) }
            glass.effect = effect
            let end: CGFloat = mine ? 7 : 21
            glass.cornerConfiguration = .corners(topLeftRadius: .fixed(21), topRightRadius: .fixed(21),
                                                bottomLeftRadius: .fixed(mine ? 21 : 7), bottomRightRadius: .fixed(end))
        }
        let contrast: UIColor = mine ? .white : .secondaryLabel
        label.textColor = contrast
        note.textColor = contrast
        label.text = line.name
        label.isHidden = line.name.isEmpty
        if line.reference?.nilIfEmpty != nil {
            note.text = MessageMarkdown.preview(line.note).nilIfEmpty ?? "查看引用"
        } else {
            note.text = [line.note.nilIfEmpty, restriction].compactMap { $0 }.joined(separator: " · ").nilIfEmpty
        }
        note.isHidden = note.text == nil
        badge.isHidden = mine || secondary || line.question != nil || line.file != nil || error
        portraitId = badge.isHidden ? nil : (line.avatar ?? defaultAvatar)
        if let name = portraitId {
            badge.image = portraits?.image(name) { [weak self] image in
                if self?.portraitId == name { self?.badge.image = image }
            } ?? roleImage(name) ?? ClientProduct.bot.logo
        } else { badge.image = nil }
        leading.constant = badge.isHidden ? 16 : 52
        permissionButton.isHidden = reviewPermission == nil
        glass.isUserInteractionEnabled = !action || !permissionButton.isHidden
        body.isUserInteractionEnabled = !action
        note.isUserInteractionEnabled = showReference != nil
        note.accessibilityTraits = showReference == nil ? .staticText : .button
        note.accessibilityHint = showReference == nil ? nil : "在对话中定位引用"
        let font = UIFont.preferredFont(forTextStyle: secondary ? .footnote : .body, compatibleWith: traitCollection)
        let key = line.role + "\u{0}" + line.text
        let reset = messageID != line.id
        if reset || rendered != key || fontSize != font.pointSize {
            let blocks: [MessageMarkdown.Block]
            source = line.markdownSource
            if let source {
                blocks = MessageMarkdown(font: font, mine: mine).blocks(source)
            } else {
                let ink: UIColor = mine ? .white : error ? .systemRed : secondary ? .secondaryLabel : .label
                blocks = [.init(kind: .prose, text: NSAttributedString(string: line.text, attributes: [.font: font, .foregroundColor: ink]))]
            }
            body.apply(blocks, mine: mine, selectable: !action, delegate: self, reset: reset)
            rendered = key
            messageID = line.id
            fontSize = font.pointSize
            updateMenu()
        }
        let width = max(body.preferredWidth, label.isHidden ? 0 : label.intrinsicContentSize.width,
                        note.isHidden ? 0 : note.intrinsicContentSize.width)
        idealWidth = min(620, max(permissionButton.isHidden ? 44 : 180, ceil(width) + 30))
        measure(contentView.bounds.width)
        accessoryType = action && permissionButton.isHidden ? .disclosureIndicator : .none
        accessibilityTraits = accessoryType == .disclosureIndicator ? .button : []
    }

    private func measure(_ available: CGFloat) {
        let width = min(idealWidth, floor(0.78 * max(100, available)))
        fit.constant = width
        textHeight.constant = max(20, body.height(for: width - 28))
    }
    override func systemLayoutSizeFitting(_ targetSize: CGSize, withHorizontalFittingPriority horizontal: UILayoutPriority,
                                          verticalFittingPriority vertical: UILayoutPriority) -> CGSize {
        measure(targetSize.width - (accessoryType == .none ? 0 : 34))
        return super.systemLayoutSizeFitting(targetSize, withHorizontalFittingPriority: horizontal, verticalFittingPriority: vertical)
    }
}

class ConversationPage: UIViewController, UITableViewDelegate, UITableViewDataSource, UITextViewDelegate {
    let api: API
    let table = UITableView()
    let field = UITextView()
    let placeholder = UILabel()
    let composer = UIStackView()
    let status = ProgressLine()
    let tools = UIStackView()
    let send = UIButton(configuration: .filled())
    let stop = UIButton(configuration: .filled())
    let modelButton = UIButton(type: .system)
    let modelMenu = ModelPicker()
    lazy var surface = ComposerSurface(input: composer)
    var lines: [Line] = []
    private var displayed: [Line] = []
    private var displayedAvatar = ""
    private var expandedTools = Set<String>()
    private var displayedContext = ""
    private let latest = UIButton(configuration: .glass())
    var portraits: BotPortraits?
    var avatar = "codaAvatar"
    var modelId = ""
    var changingModel = false
    private var answering: Set<String> = []
    private weak var questionPanel: UIViewController?
    private var openedQuestion: (card: Record, context: String)?
    var catalog: [ClientModel] = []
    var busy = false {
        didSet {
            if busy != oldValue { setStatus(busy ? "正在思考…" : "") }
            updateActions()
        }
    }
    var canWrite = true { didSet { updateActions() } }
    var liveTask: Task<Void, Never>?
    private var rendering: Task<Void, Never>?
    private var fieldHeight: NSLayoutConstraint!
    private var fieldWidth: CGFloat = 0
    private var backgroundTask: UIBackgroundTaskIdentifier = .invalid
    private var surfaceFollowsKeyboard = false

    init(_ api: API) {
        self.api = api
        super.init(nibName: nil, bundle: nil)
    }
    required init?(coder: NSCoder) { nil }
    deinit { liveTask?.cancel(); rendering?.cancel() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        table.backgroundColor = .clear
        table.delegate = self
        table.dataSource = self
        table.separatorStyle = .none
        table.keyboardDismissMode = .interactive
        table.rowHeight = UITableView.automaticDimension
        table.estimatedRowHeight = 76
        table.register(ToolStatusCell.self, forCellReuseIdentifier: "toolStatus")
        table.register(Bubble.self, forCellReuseIdentifier: "bubble")
        field.backgroundColor = .clear
        field.textContainer.lineFragmentPadding = 0
        field.textContainerInset = .init(top: 11, left: 3, bottom: 11, right: 3)
        field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        field.font = .preferredFont(forTextStyle: .body)
        field.adjustsFontForContentSizeCategory = true
        field.accessibilityLabel = "消息"
        field.delegate = self
        placeholder.font = field.font
        placeholder.adjustsFontForContentSizeCategory = true
        registerForTraitChanges([UITraitPreferredContentSizeCategory.self]) { (page: ConversationPage, _: UITraitCollection) in
            page.field.font = .preferredFont(forTextStyle: .body, compatibleWith: page.traitCollection)
            page.placeholder.font = page.field.font
            page.textViewDidChange(page.field)
            page.table.reloadData()
        }
        placeholder.textColor = .placeholderText
        placeholder.isUserInteractionEnabled = false
        placeholder.translatesAutoresizingMaskIntoConstraints = false
        field.addSubview(placeholder)
        NSLayoutConstraint.activate([
            placeholder.leadingAnchor.constraint(equalTo: field.frameLayoutGuide.leadingAnchor, constant: 3),
            placeholder.topAnchor.constraint(equalTo: field.frameLayoutGuide.topAnchor, constant: 11),
            placeholder.trailingAnchor.constraint(lessThanOrEqualTo: field.frameLayoutGuide.trailingAnchor, constant: -3)
        ])
        fieldHeight = field.heightAnchor.constraint(equalToConstant: 44)
        fieldHeight.isActive = true
        composer.axis = .vertical
        composer.isLayoutMarginsRelativeArrangement = true
        composer.directionalLayoutMargins = .init(top: 6, leading: 8, bottom: 6, trailing: 8)
        composer.spacing = 4
        composer.addArrangedSubview(tools)
        tools.alignment = .center
        tools.spacing = 6
        tools.addArrangedSubview(field)
        var picker = UIButton.Configuration.glass()
        picker.cornerStyle = .capsule
        picker.contentInsets = .zero
        picker.preferredSymbolConfigurationForImage = .init(pointSize: 18, weight: .medium)
        modelButton.configuration = picker
        let modelWidth = modelButton.widthAnchor.constraint(equalToConstant: 40)
        modelWidth.priority = UILayoutPriority(999)
        modelWidth.isActive = true
        modelButton.heightAnchor.constraint(equalToConstant: 40).isActive = true
        showModel("")
        modelButton.addAction(UIAction { [weak self] _ in self?.pickModel() }, for: .primaryActionTriggered)
        tools.addArrangedSubview(modelButton)
        stop.accessibilityLabel = "停止"
        stop.addAction(touchAction(.stop) { [weak self] _ in self?.stopTurn() }, for: .touchUpInside)
        send.accessibilityLabel = "发送"
        send.addAction(UIAction { [weak self] _ in self?.submit() }, for: .touchUpInside)
        for (button, symbol) in [(stop, "stop.fill"), (send, "arrow.up")] {
            var style = UIButton.Configuration.filled()
            style.image = icon(symbol)
            style.preferredSymbolConfigurationForImage = .init(pointSize: 19, weight: .semibold)
            style.cornerStyle = .capsule
            style.contentInsets = .zero
            style.baseBackgroundColor = .label
            style.baseForegroundColor = .systemBackground
            button.configuration = style
            tools.addArrangedSubview(button)
            let width = button.widthAnchor.constraint(equalToConstant: 40)
            width.priority = UILayoutPriority(999)
            width.isActive = true
            button.heightAnchor.constraint(equalToConstant: 40).isActive = true
        }
        let panel = UIStackView(arrangedSubviews: [status, surface.transcript, surface])
        panel.axis = .vertical
        panel.spacing = 6
        surface.transform = CGAffineTransform(translationX: 0, y: 20)
        for sub in [table, panel] { sub.translatesAutoresizingMaskIntoConstraints = false; view.addSubview(sub) }
        latest.configuration?.image = UIImage(systemName: "arrow.down")
        latest.configuration?.cornerStyle = .capsule
        latest.accessibilityLabel = "回到最新消息"
        latest.isHidden = true
        latest.translatesAutoresizingMaskIntoConstraints = false
        latest.addAction(touchAction { [weak self] _ in
            guard let self, !displayed.isEmpty else { return }
            table.scrollToRow(at: IndexPath(row: displayed.count - 1, section: 0), at: .bottom,
                              animated: !UIAccessibility.isReduceMotionEnabled)
        }, for: .touchUpInside)
        view.addSubview(latest)
        let safe = view.safeAreaLayoutGuide
        view.addSubview(modelMenu)
        modelMenu.align(above: modelButton)
        let bottom = panel.bottomAnchor.constraint(equalTo: safe.bottomAnchor, constant: -6)
        bottom.priority = .defaultHigh
        NSLayoutConstraint.activate([
            latest.widthAnchor.constraint(equalToConstant: 44), latest.heightAnchor.constraint(equalToConstant: 44),
            latest.centerXAnchor.constraint(equalTo: table.centerXAnchor),
            latest.bottomAnchor.constraint(equalTo: table.bottomAnchor, constant: -10),
            table.topAnchor.constraint(equalTo: safe.topAnchor), table.bottomAnchor.constraint(equalTo: panel.topAnchor, constant: -6),
            table.leadingAnchor.constraint(equalTo: safe.leadingAnchor), table.trailingAnchor.constraint(equalTo: safe.trailingAnchor),
            panel.centerXAnchor.constraint(equalTo: safe.centerXAnchor), panel.leadingAnchor.constraint(greaterThanOrEqualTo: safe.leadingAnchor, constant: 12),
            panel.widthAnchor.constraint(lessThanOrEqualToConstant: 800),
            panel.bottomAnchor.constraint(lessThanOrEqualTo: view.keyboardLayoutGuide.topAnchor, constant: -6), bottom
        ])
        let width = panel.widthAnchor.constraint(equalTo: safe.widthAnchor, constant: -24)
        width.priority = .defaultHigh
        width.isActive = true
        updateActions()
        NotificationCenter.default.addObserver(self, selector: #selector(resume), name: UIApplication.willEnterForegroundNotification, object: nil)
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        let keyboard = view.keyboardLayoutGuide.layoutFrame
        let followsKeyboard = keyboard.height > 0.5 && keyboard.minY < view.bounds.maxY - 1
        if followsKeyboard != surfaceFollowsKeyboard {
            surfaceFollowsKeyboard = followsKeyboard
            surface.transform = followsKeyboard ? .identity : CGAffineTransform(translationX: 0, y: 20)
        }
        let spacing: CGFloat = tools.bounds.width < 316 ? 4 : 6
        if tools.spacing != spacing { tools.spacing = spacing }
        if field.bounds.width != fieldWidth { sizeDraft() }
        updateLatest()
    }

    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        if scrollView === table { updateLatest() }
    }

    private var distanceToEnd: CGFloat {
        table.contentSize.height + table.adjustedContentInset.bottom - table.bounds.maxY
    }

    private func updateLatest() {
        latest.isHidden = displayed.isEmpty || table.isHidden || distanceToEnd <= 70
    }

    private func sizeDraft() {
        guard let font = field.font, field.bounds.width > 0 else { return }
        fieldWidth = field.bounds.width
        let minimum = max(44, ceil(font.lineHeight) + 22)
        let fit = field.sizeThatFits(CGSize(width: fieldWidth, height: .greatestFiniteMagnitude))
        let height = max(minimum, min(160, ceil(fit.height)))
        if fieldHeight.constant != height { fieldHeight.constant = height }
    }

    func showModel(_ id: String, title: String? = nil, symbol: String? = nil) {
        let label = title ?? (id.isEmpty ? "选择模型" : modelName(id))
        let image = symbol.flatMap(icon) ?? ModelIcon.image(for: id) ?? ModelIcon.image(for: label) ?? icon("sparkles")
        modelButton.configuration?.image = image
        modelButton.accessibilityLabel = label
        modelButton.toolTip = label
    }

    @objc func resume() {}
    func stopWatching() {
        liveTask?.cancel()
        liveTask = nil
        endBackground()
    }
    func beginBackground() {
        endBackground()
        backgroundTask = UIApplication.shared.beginBackgroundTask(withName: "完成对话") { [weak self] in self?.endBackground() }
    }
    func endBackground() {
        guard backgroundTask != .invalid else { return }
        UIApplication.shared.endBackgroundTask(backgroundTask)
        backgroundTask = .invalid
    }

    func setStatus(_ text: String, _ phase: PixelStatusKind? = nil) {
        status.show(text, phase ?? (busy ? .thinking : nil))
    }
    func addTool(_ symbol: String, _ title: String, leading: Bool = false, action: @escaping () -> Void) -> UIButton {
        var config = UIButton.Configuration.glass()
        config.cornerStyle = .capsule
        config.preferredSymbolConfigurationForImage = .init(pointSize: 18)
        config.contentInsets = .zero
        let button = UIButton(configuration: config)
        button.accessibilityLabel = title
        button.setImage(icon(symbol), for: .normal)
        button.addAction(UIAction { _ in action() }, for: .touchUpInside)
        let width = button.widthAnchor.constraint(equalToConstant: 40)
        width.priority = UILayoutPriority(999)
        width.isActive = true
        button.heightAnchor.constraint(equalToConstant: 40).isActive = true
        tools.insertArrangedSubview(button, at: leading ? 0 : max(0, tools.arrangedSubviews.count - 2))
        return button
    }
    var hasInput: Bool { !field.text.trimmed.isEmpty }
    var allowAppend: Bool { false }
    func updateActions() {
        guard isViewLoaded else { return }
        closeExpiredQuestion()
        stop.isHidden = !busy
        stop.isEnabled = canWrite
        send.isHidden = busy && !allowAppend
        send.isEnabled = hasInput && canWrite && !changingModel && (!busy || allowAppend)
        field.isEditable = canWrite && !surface.listening
        modelButton.isEnabled = !busy && canWrite && !changingModel
        placeholder.isHidden = !field.text.isEmpty
        surface.light.set(active: busy || field.isFirstResponder || surface.listening, listening: surface.listening)
    }

    func textViewDidChange(_ textView: UITextView) {
        sizeDraft()
        updateActions()
    }
    func textViewDidBeginEditing(_ textView: UITextView) { updateActions() }
    func textViewDidEndEditing(_ textView: UITextView) { updateActions() }
    override var keyCommands: [UIKeyCommand]? {
        [UIKeyCommand(input: "\r", modifierFlags: .command, action: #selector(keySend))]
    }
    @objc private func keySend() { if send.isEnabled { submit() } }
    func submit() {}
    func stopTurn() {}
    func answer(_ q: Record, _ input: Record) async throws {}
    func openFile(_ file: Record) {}
    func modelName(_ id: String) -> String {
        if let model = catalog.first(where: { $0.modelId == id }) { return model.label }
        if id.hasPrefix("custom:") { return id.split(separator: ":", maxSplits: 2).last.map(String.init) ?? "选择模型" }
        return id
    }

    func selectModel(_ id: String) async throws {
        modelId = id
        showModel(id)
    }
    var conversationContext: String { "" }
    func pickModel() {
        guard modelButton.isEnabled, !modelButton.isHidden else { return }
        TouchFeedback.play(.tap)
        modelMenu.menu = UIMenu(children: [ModelMenu.deferred { [weak self] in
            guard let self, canWrite, !busy else { return [] }
            return try await modelActions()
        }])
        modelMenu.reveal()
    }
    var modelContext: String { conversationContext }
    var selectedModelId: String { modelId }
    func modelActions() async throws -> [UIMenuElement] {
        let context = modelContext
        let models = try await api.models()
        guard context == modelContext, canWrite, !busy else { return [] }
        return try modelChoices(models)
    }

    func modelChoices(_ models: [ClientModel]) throws -> [UIMenuElement] {
        let context = modelContext
        guard !models.isEmpty else {
            throw ServiceError(api.device == nil ? "暂无可用模型，请先登录或添加供应商" : "电脑账号没有可用模型")
        }
        catalog = models
        return ModelMenu.choices(models, selected: selectedModelId) { [weak self] id in
            guard let self, context == modelContext, !changingModel, !busy, canWrite, id != selectedModelId else { return }
            changingModel = true
            updateActions()
            performTask {
                defer { self.changingModel = false; self.updateActions() }
                guard context == self.modelContext, self.canWrite, !self.busy else { return }
                try await self.selectModel(id)
            }
        }
    }

    func render(_ toBottom: Bool = false) {
        closeExpiredQuestion()
        rendering?.cancel()
        rendering = nil
        defer { updateLatest() }
        let sameContext = displayedContext == conversationContext
        if !sameContext {
            displayedContext = conversationContext
            expandedTools.removeAll()
        }
        let nearEnd = distanceToEnd <= 70
        let follow = toBottom || (nearEnd && !table.isDragging && !table.isDecelerating)
        let previous = displayed
        displayed = lines
        if !expandedTools.isEmpty {
            expandedTools.formIntersection(displayed.lazy.filter { !$0.calls.isEmpty }.map(\.id))
        }
        let sameAvatar = displayedAvatar == avatar
        displayedAvatar = avatar
        if !toBottom && sameContext && sameAvatar && previous.elementsEqual(displayed, by: { ($0.role == "tool") == ($1.role == "tool") }) {
            let changed = displayed.indices.compactMap { i -> IndexPath? in
                let a = previous[i], b = displayed[i]
                if a.id == b.id && a.text == b.text && a.role == b.role && a.note == b.note &&
                    a.calls.count == b.calls.count && (!expandedTools.contains(b.id) || (a.calls as NSArray).isEqual(to: b.calls)) &&
                    a.name == b.name && a.avatar == b.avatar && a.reference == b.reference && a.removal == b.removal &&
                    (a.question as NSDictionary?) == (b.question as NSDictionary?) &&
                    a.question.flatMap(questionRestriction) == b.question.flatMap(questionRestriction) {
                    return nil
                }
                return IndexPath(row: i, section: 0)
            }
            if changed.isEmpty { return }
            UIView.performWithoutAnimation { table.reconfigureRows(at: changed) }
        } else {
            table.reloadData()
        }
        if follow && !displayed.isEmpty {
            table.layoutIfNeeded()
            table.scrollToRow(at: IndexPath(row: displayed.count - 1, section: 0), at: .bottom, animated: false)
        }
    }

    func questionRestriction(_ card: Record) -> String? {
        card.flag("desktopOnly") ? "仅可在电脑上处理" : nil
    }

    func showPending(_ question: Record) {
        let prompt = question.flag("permission") ? "等你授权…" : "等你回答…"
        setStatus(questionRestriction(question) ?? prompt, .asking)
    }

    func increment(_ event: Record, kernel: String? = nil) {
        let type = event.text("type")
        let id = event.text("blockId", event.text("id", type))
        switch type {
        case "thinking":
            setStatus("正在思考…", .thinking)
            return
        case "text":
            setStatus("正在回复…", .writing)
            let index = lines.lastIndex { $0.id == id }
            let content = event.text("content", (index.map { lines[$0].text } ?? "") + event.text("delta"))
            if let index {
                lines[index].text = content
                if let kernel { lines[index].kernel = kernel }
            } else {
                var row = Line(content, role: type, id: id)
                row.kernel = kernel
                lines.append(row)
            }
        case "question", "questionSettled":
            let callId = event.text("callId")
            guard !callId.isEmpty else { return }
            let position = lines.firstIndex { $0.question != nil && $0.id == callId }
            if type == "questionSettled" || event.flag("answered") {
                if let position { lines.remove(at: position) }
                if let pending = lines.last(where: { $0.question != nil })?.question { showPending(pending) }
                else { setStatus("正在思考…", .thinking) }
            } else {
                showPending(event)
                if let position { lines[position] = .prompt(event) } else { lines.append(.prompt(event)) }
            }
            closeExpiredQuestion()
        case "tool":
            let tool = event.object("tool")
            let name = tool.text("name")
            let question = tool.object("question")
            if !question.isEmpty && !question.flag("answered") {
                showPending(question)
            } else if tool.text("status") != "running" {
                setStatus("正在思考…", .thinking)
            } else {
                let phase: PixelStatusKind
                if name.range(of: "search|find|grep|glob|fetch|read|list|lookup|inspect|query|browse|get", options: [.regularExpression, .caseInsensitive]) != nil {
                    phase = .searching
                } else if name.range(of: "write|edit|draft|create|save|update|patch|append|compose|generate|post|send", options: [.regularExpression, .caseInsensitive]) != nil {
                    phase = .writing
                } else { phase = .running }
                setStatus(toolTitle(tool).nilIfEmpty ?? "正在处理…", phase)
            }
        case "error":
            lines.append(Line(event.text("message", "本轮未完成") + (event.flag("noCharge") ? "（本次未扣费）" : ""), role: "error"))
        default: return
        }
        guard rendering == nil else { return }
        rendering = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(65))
            if Task.isCancelled { return }
            self?.rendering = nil
            self?.render()
        }
    }

    func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int { displayed.count }
    func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        guard displayed.indices.contains(indexPath.row) else { return UITableViewCell() }
        let line = displayed[indexPath.row]
        if line.role == "tool", let cell = tableView.dequeueReusableCell(withIdentifier: "toolStatus", for: indexPath) as? ToolStatusCell {
            cell.apply(line, expanded: expandedTools.contains(line.id))
            cell.toggle = { [weak self, weak cell] in
                guard let self, let cell, let path = table.indexPath(for: cell) else { return }
                let id = displayed[path.row].id
                let opening = expandedTools.insert(id).inserted
                if !opening { expandedTools.remove(id) }
                if UIAccessibility.isReduceMotionEnabled {
                    UIView.performWithoutAnimation {
                        self.table.reconfigureRows(at: [path])
                        self.table.layoutIfNeeded()
                        if opening { self.table.scrollToRow(at: path, at: .top, animated: false) }
                    }
                } else {
                    table.reloadRows(at: [path], with: .fade)
                    if opening { table.scrollToRow(at: path, at: .top, animated: true) }
                }
                updateLatest()
            }
            return cell
        }
        guard let cell = tableView.dequeueReusableCell(withIdentifier: "bubble", for: indexPath) as? Bubble else { return UITableViewCell() }
        cell.removeMessage = removalAction(for: line)
        cell.showReference = line.reference?.nilIfEmpty.map { reference in
            { [weak self] in self?.locateReference(reference) }
        }
        let restriction = line.question.flatMap(questionRestriction)
        if let card = line.question, card.flag("permission"), !card.flag("answered"), restriction == nil {
            cell.reviewPermission = { [weak self] in self?.openQuestion(card) }
        } else {
            cell.reviewPermission = nil
        }
        cell.apply(line, defaultAvatar: displayedAvatar, portraits: portraits, restriction: restriction)
        return cell
    }

    func findInConversation(room: Bool) {
        guard presentedViewController == nil else { return }
        field.resignFirstResponder()
        let context = conversationContext
        let page = ChatFindPage(lines: displayed, room: room) { [weak self] id in
            guard let self, conversationContext == context, viewIfLoaded?.window != nil else { return }
            guard let row = displayed.firstIndex(where: { $0.id == id }) else {
                showError(ServiceError("对话内容已更新，请重新查找"))
                return
            }
            let target = IndexPath(row: row, section: 0)
            table.scrollToRow(at: target, at: .middle, animated: false)
            table.layoutIfNeeded()
            table.selectRow(at: target, animated: false, scrollPosition: .none)
            table.deselectRow(at: target, animated: !UIAccessibility.isReduceMotionEnabled)
            UIAccessibility.post(notification: .layoutChanged, argument: table.cellForRow(at: target))
        }
        sheet(page)
    }

    func removalAction(for line: Line) -> (() -> Void)? { nil }

    func refreshMessageActions() {
        for index in table.indexPathsForVisibleRows ?? [] where displayed.indices.contains(index.row) {
            let cell = table.cellForRow(at: index) as? Bubble
            cell?.removeMessage = removalAction(for: displayed[index.row])
        }
    }

    func tableView(_ tableView: UITableView, trailingSwipeActionsConfigurationForRowAt indexPath: IndexPath) -> UISwipeActionsConfiguration? {
        guard displayed.indices.contains(indexPath.row), let remove = removalAction(for: displayed[indexPath.row]) else { return nil }
        let action = UIContextualAction(style: .destructive, title: "删除") { _, _, complete in
            complete(false)
            remove()
        }
        action.image = icon("trash")
        let swipe = UISwipeActionsConfiguration(actions: [action])
        swipe.performsFirstActionWithFullSwipe = false
        return swipe
    }

    func tableView(_ tableView: UITableView, contextMenuConfigurationForRowAt indexPath: IndexPath,
                   point: CGPoint) -> UIContextMenuConfiguration? {
        guard displayed.indices.contains(indexPath.row) else { return nil }
        let line = displayed[indexPath.row]
        let extra = Bubble.actions(source: line.markdownSource, remove: removalAction(for: line))
        guard !extra.isEmpty else { return nil }
        return UIContextMenuConfiguration(identifier: nil, previewProvider: nil) { actions in
            UIMenu(children: actions + extra)
        }
    }

    func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        guard displayed.indices.contains(indexPath.row) else { return }
        let line = displayed[indexPath.row]
        if let file = line.file { TouchFeedback.play(.tap); openFile(file) }
        else if let q = line.question { openQuestion(q) }
        else if let reference = line.reference { locateReference(reference) }
    }

    private func locateReference(_ reference: String) {
        guard !reference.isEmpty, let index = displayed.firstIndex(where: { $0.id == reference }) else { return }
        TouchFeedback.play(.selection)
        table.scrollToRow(at: IndexPath(row: index, section: 0), at: .middle, animated: true)
    }

    private func canAnswer(_ card: Record, context: String) -> Bool {
        let id = card.text("callId")
        guard canWrite, context == conversationContext, !id.isEmpty,
              questionRestriction(card) == nil, !card.flag("answered") else { return false }
        // 重连会重新计算截止时间，快照也不含增量事件号。其余请求内容必须一致。
        func content(_ record: Record) -> Record {
            record.filter { $0.key != "eventId" && $0.key != "deadlineMs" }
        }
        return lines.contains { line in
            guard line.id == id, let current = line.question, questionRestriction(current) == nil else { return false }
            return NSDictionary(dictionary: content(current)).isEqual(to: content(card))
        }
    }

    private func closeExpiredQuestion() {
        guard let panel = questionPanel else { openedQuestion = nil; return }
        guard let openedQuestion, !canAnswer(openedQuestion.card, context: openedQuestion.context) else { return }
        questionPanel = nil
        self.openedQuestion = nil
        if !panel.isBeingDismissed { panel.dismiss(animated: true) }
    }

    private func openQuestion(_ q: Record) {
        guard questionRestriction(q) == nil, presentedViewController == nil else { return }
        guard canWrite else { showError(ServiceError("请先接管当前会话")); return }
        let context = conversationContext
        let id = q.text("callId")
        guard !answering.contains(id), canAnswer(q, context: context) else { return }
        // 界面展示时与实际提交前都要核对请求，电脑可能在这期间处理或收回。
        TouchFeedback.play(.tap)
        askQuestion(q) { [weak self] input in
            self?.performTask { [weak self] in
                guard let self, canAnswer(q, context: context), answering.insert(id).inserted else { return }
                defer { answering.remove(id) }
                do { try await answer(q, input) }
                catch {
                    if canAnswer(q, context: context) { throw error }
                    return
                }
                guard context == conversationContext else { return }
                TouchFeedback.play(.success, from: self)
                lines.removeAll { $0.question != nil && $0.id == id }
                render()
            }
        }
        questionPanel = presentedViewController
        openedQuestion = (q, context)
    }

    func askQuestion(_ q: Record, reply: @escaping (Record) -> Void) {
        let permission = q.flag("permission")
        let title = q.text("title", permission ? "需要授权" : "需要回答")
        var message = q.text("question", q.text("message"))
        if permission, let args = q["toolArgs"] {
            // 只展示宿主随卡片提供的内容，不从工具历史补入原始参数。
            if let text = args as? String, !text.isEmpty {
                message += "\n\n" + text
            } else if JSONSerialization.isValidJSONObject(args),
                      let data = try? JSONSerialization.data(withJSONObject: args, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]) {
                message += "\n\n" + String(decoding: data, as: UTF8.self)
            }
        }
        let alert = UIAlertController(title: title, message: message, preferredStyle: .alert)
        let names = (q["options"] as? [String]) ?? (permission ? [] : q.rows("botChoice").map { $0.text("label", $0.text("name")) })
        var seen = Set<String>()
        let options = names.filter { !$0.isEmpty && seen.insert($0).inserted }
        if !permission && q.flag("multiple") && !options.isEmpty {
            choose(title, rows: options.map { Item($0, id: $0) }, multiple: true) { ids in
                if !ids.isEmpty { reply(["answer": ids.joined(separator: "、")]) }
            }
            return
        }
        for name in options {
            let reject = permission && name == "拒绝"
            alert.addAction(dialogAction(title: name, style: reject ? .destructive : .default) { _ in
                reply(["answer": name])
            })
        }
        if options.isEmpty && !permission {
            alert.addTextField()
            alert.addAction(dialogAction(title: "回答", style: .default) { [weak alert] _ in
                if let value = alert?.textFields?.first?.text?.trimmed.nilIfEmpty { reply(["answer": value]) }
            })
        }
        if permission && !options.contains("拒绝") {
            alert.addAction(dialogAction(title: "拒绝", style: .destructive) { _ in reply(["cancelled": true]) })
        } else if !permission {
            alert.addAction(dialogAction(title: "跳过", style: .destructive) { _ in reply(["skipped": true]) })
        }
        alert.addAction(dialogAction(title: "稍后", style: .cancel))
        present(alert, animated: true)
    }
}
