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
    var coordinate: AmapCoordinate?
    let photos: [URL]
}

private struct AmapForecast {
    let day: String
    let weather: String
    let temperature: String
}

/// 公共交通方案里的一段。高德只给站名，个别步行段带坐标。
private struct AmapLeg {
    enum Kind { case walk, bus, rail }
    let kind: Kind
    let name: String
    let from: String
    let to: String
    var via: [String] = []
    var start: AmapCoordinate?
    var end: AmapCoordinate?
}

private struct AmapToolModel {
    /// 工具结果自带沿路坐标。
    var traced = false
    var legs: [AmapLeg] = []
    /// 跨城方案的到达城市。
    var arrival = ""
    var travel: MKDirectionsTransportType?
    var meters: Double?
    enum Kind { case place, route, weather }

    let kind: Kind
    let title: String
    let badge: String
    var places: [AmapPlace]
    /// 搜索所在城市，用来匹配地点位置。
    var city = ""
    let route: [AmapCoordinate]
    let origin: String
    let destination: String
    let distance: String
    let duration: String
    let weather: String
    let weatherPlace: String
    let forecasts: [AmapForecast]
    /// 天气工具的完整结果，供详情页使用。
    var report: Record = [:]
    var planCount = 1
    /// 天气数据来源，按来源要求署名。
    var credit = ""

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
        // 明确写出经纬度的结果可能在境外，不按国内范围排除。
        guard let longitude, let latitude, abs(longitude) <= 180, abs(latitude) <= 90 else { return nil }
        return AmapCoordinate(longitude: longitude, latitude: latitude)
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

    /// 沿路坐标。原始接口把它分在各步里，按行进顺序拼接。
    private static func track(_ value: Any?, depth: Int = 0) -> [AmapCoordinate] {
        guard depth < 7, let value else { return [] }
        if let text = value as? String {
            return text.split { ";|".contains($0) }.compactMap { coordinate(String($0)) }
        }
        if let record = object(value) {
            if let line = record["polyline"] {
                let points = track(object(line)?["polyline"] ?? line, depth: depth + 1)
                if points.count > 1 { return points }
            }
            return ["steps", "segments", "walking", "bus", "buslines"].flatMap { key in
                record[key].map { $0 is String ? [] : track($0, depth: depth + 1) } ?? []
            }
        }
        return array(value).flatMap { $0 is String ? [] : track($0, depth: depth + 1) }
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
        if name.hasPrefix("mcp_maps_") || ["nearbyPlaces", "planRoute", "localWeather"].contains(name) { return true }
        let result = payload(tool["result"]) ?? [:]
        return text(object(result["details"])?["toolName"]).hasPrefix("maps_")
    }

    /// 一次路线查询里的各个方案。其他工具只有一份内容。
    static func plans(_ tool: Record) -> [AmapToolModel] {
        guard let first = AmapToolModel(tool) else { return [] }
        guard first.kind == .route else { return [first] }
        return [first] + (1..<max(1, min(first.planCount, 4))).compactMap { AmapToolModel(tool, plan: $0) }
    }

    private static func legs(_ path: Record) -> [AmapLeg] {
        array(path["segments"]).flatMap { value -> [AmapLeg] in
            let segment = object(value) ?? [:]
            var result: [AmapLeg] = []
            if let walk = object(segment["walking"]), let from = coordinate(walk["origin"]), let to = coordinate(walk["destination"]) {
                result.append(AmapLeg(kind: .walk, name: "步行", from: "", to: "", start: from, end: to))
            }
            if let line = object(array(object(segment["bus"])?["buslines"]).first) {
                let name = text(line["name"]).components(separatedBy: "(").first ?? ""
                let metro = ["地铁", "轨道", "号线"].contains { name.contains($0) }
                func stop(_ value: Any?) -> String {
                    let stop = text(object(value)?["name"])
                    return stop.isEmpty || !metro || stop.hasSuffix("站") ? stop : stop + "地铁站"
                }
                result.append(AmapLeg(kind: metro ? .rail : .bus, name: name, from: stop(line["departure_stop"]), to: stop(line["arrival_stop"]),
                                      via: metro ? array(line["via_stops"]).map(stop) : [],
                                      start: coordinate(object(line["departure_stop"])?["location"]), end: coordinate(object(line["arrival_stop"])?["location"])))
            }
            if let rail = object(segment["railway"]), let name = text(rail["name"]).nilIfEmpty {
                // 形如「K7139(海口东-三亚)」。
                let parts = name.split { "()（）".contains($0) }.map(String.init)
                let ends = parts.count > 1 ? parts[1].split(separator: "-").map(String.init) : []
                func station(_ value: Any?, _ fallback: String?) -> String {
                    let station = first(object(value)?["name"], fallback)
                    return station.isEmpty || station.hasSuffix("站") ? station : station + "站"
                }
                result.append(AmapLeg(kind: .rail, name: parts.first ?? name, from: station(rail["departure_stop"], ends.first),
                                      to: station(rail["arrival_stop"], ends.count > 1 ? ends.last : nil),
                                      start: coordinate(object(rail["departure_stop"])?["location"]), end: coordinate(object(rail["arrival_stop"])?["location"])))
            }
            return result
        }
    }

    /// 起终点相近的路线查询属于同一次出行。
    func sameTrip(_ other: AmapToolModel) -> Bool {
        guard kind == .route, other.kind == .route, route.count > 1, other.route.count > 1 else { return false }
        func near(_ a: AmapCoordinate, _ b: AmapCoordinate) -> Bool { abs(a.latitude - b.latitude) < 0.001 && abs(a.longitude - b.longitude) < 0.001 }
        return near(route[0], other.route[0]) && near(route[route.count - 1], other.route[other.route.count - 1])
    }

    var itinerary: String { legs.filter { $0.kind != .walk }.map(\.name).joined(separator: " → ") }

    init?(_ tool: Record, plan: Int = 0) {
        guard Self.supports(tool) else { return nil }
        let name = tool.text("name")
        let raw = Self.payload(tool["result"]) ?? [:]
        let details = Self.object(raw["details"]) ?? raw
        let source = Self.payload(raw) ?? raw
        let toolName = Self.first(name, details["toolName"])

        if toolName.lowercased().contains("weather") {
            let rows = Self.array(source["forecasts"] ?? source["casts"] ?? source["weather"]).compactMap { row -> AmapForecast? in
                let record = Self.object(row) ?? [:]
                let date = Self.first(record["date"], record["week"])
                let day = [Self.text(record["day"]), Self.text(record["day"]).isEmpty ? date : String(date.suffix(5))].filter { !$0.isEmpty }.joined(separator: " ")
                let weather = Self.first(record["dayweather"], record["weather"], record["dayWeather"])
                let range = [record["daytemp"], record["nighttemp"]].map(Self.text).filter { !$0.isEmpty }.map { $0 + "°" }
                let temperature = range.isEmpty ? Self.text(record["temperature"]) : range.joined(separator: " / ")
                return day.isEmpty && weather.isEmpty && temperature.isEmpty ? nil : AmapForecast(day: day, weather: weather, temperature: temperature)
            }
            kind = .weather; title = "天气概览"; badge = Self.first(source["city"], source["province"])
            places = []; route = []; origin = ""; destination = ""; distance = ""; duration = ""
            let now = [Self.text(source["weather"]), Self.text(source["temperature"]).nilIfEmpty.map { $0 + "°" } ?? ""].filter { !$0.isEmpty }
            weather = now.isEmpty ? Self.text(source["report"]) : now.joined(separator: " ")
            credit = Self.text(source["source"])
            weatherPlace = Self.first(source["city"], source["province"], source["adcode"])
            forecasts = Array(rows.prefix(7)); report = source; return
        }

        if toolName == "planRoute" {
            let rows = Self.array(source["routes"]).compactMap(Self.object)
            let row = rows.indices.contains(plan) ? rows[plan] : [:]
            let from = Self.object(source["origin"]) ?? [:], to = Self.object(source["destination"]) ?? [:]
            let mode = Self.text(row["mode"])
            planCount = rows.count
            travel = ["driving": .automobile, "walking": .walking, "cycling": .cycling][mode]
            meters = Self.number(row["distance"])
            kind = .route; title = "路线规划"
            badge = ["driving": "驾车", "transit": "公共交通", "walking": "步行", "cycling": "骑行"][mode] ?? ""
            places = []; route = [from["location"], to["location"]].compactMap(Self.coordinate)
            origin = Self.text(from["name"]).nilIfEmpty ?? "起点"; destination = Self.text(to["name"]).nilIfEmpty ?? "终点"
            distance = Self.formatDistance(row["distance"]); duration = Self.formatDuration(row["duration"])
            weather = ""; weatherPlace = ""; forecasts = []; return
        }

        if toolName.contains("direction_") || toolName.contains("distance") {
            let routeSource = Self.object(source["route"]) ?? source
            let paths = Self.array(routeSource["paths"] ?? routeSource["transits"] ?? source["paths"])
            planCount = paths.count
            let firstPath = Self.object(paths.indices.contains(plan) ? paths[plan] : nil) ?? routeSource
            let originPair = Self.coordinate(routeSource["origin"] ?? source["origin"] ?? Self.object(tool["args"])?["origin"])
            let destinationPair = Self.coordinate(routeSource["destination"] ?? source["destination"] ?? Self.object(tool["args"])?["destination"])
            let track = Self.track(firstPath).nilIfShort ?? Self.track(routeSource["polyline"])
            let points = track.count >= 2 ? track : [originPair, destinationPair].compactMap { $0 }
            traced = track.count > 2
            let args = Self.object(Self.parse(tool["args"])) ?? [:]
            city = Self.text(args["city"]); arrival = Self.first(args["cityd"], args["city"])
            legs = toolName.contains("transit") ? Self.legs(firstPath) : []
            travel = toolName.contains("transit") ? nil : toolName.contains("walking") ? .walking
                : toolName.contains("bicycling") ? .cycling : .automobile
            meters = Self.number(firstPath["distance"] ?? routeSource["distance"])
            kind = .route; title = "路线规划"
            badge = toolName.contains("transit") ? "公共交通" : toolName.contains("walking") ? "步行" : toolName.contains("bicycling") ? "骑行" : "驾车"
            places = []; route = points
            // 高德常只返回经纬度，对人没有意义。
            func named(_ text: String, _ fallback: String) -> String { text.isEmpty || Self.coordinate(text) != nil ? fallback : text }
            origin = named(Self.first(routeSource["origin"], source["origin"], Self.object(tool["args"])?["origin"]), "起点")
            destination = named(Self.first(routeSource["destination"], source["destination"], Self.object(tool["args"])?["destination"]), "终点")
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
                             address: [toolName == "nearbyPlaces" ? Self.formatDistance(row["distance"]) : "",
                                       Self.first(row["address"], row["formatted_address"], row["pname"], row["city"])].filter { !$0.isEmpty }.joined(separator: " · "),
                             detail: Self.first(row["type"], row["tel"], row["business_area"], row["category"]),
                             coordinate: location, photos: Self.photoURLs(row))
        }
        city = Self.first(Self.object(Self.parse(tool["args"]))?["city"], Self.object(sourceRows.first)?["cityname"])
        kind = .place; title = places.count > 1 ? "地点推荐" : (toolName.contains("geocode") ? "地址解析" : "地点详情")
        badge = places.isEmpty ? "已定位" : "\(places.count) 个结果"
        route = []; origin = ""; destination = ""; distance = ""; duration = ""
        weather = ""; weatherPlace = ""; forecasts = []
    }
}

private extension [AmapCoordinate] {
    var nilIfShort: Self? { count >= 2 ? self : nil }
}

/// 地图上的一段线。`real` 沿真实道路，否则只按站点或起终点连接。
private struct TracePiece {
    let line: MKPolyline
    let real: Bool
}

/// 高德 MCP 工具只返回文字步骤、不带沿路坐标。缺少时按相同起终点和出行方式向系统地图取轨迹，
/// 多条备选取里程最接近高德结果的一条。公共交通按站点逐段拼接。只留在内存。
@MainActor
private enum RouteTrace {
    private static var known: [String: [TracePiece]] = [:]

    private static func key(_ model: AmapToolModel) -> String {
        "\(model.travel?.rawValue ?? 0)|\(model.route.first as Any)|\(model.route.last as Any)|\(model.meters ?? 0)|"
            + model.legs.map { $0.name + $0.from + $0.to }.joined(separator: ">")
    }

    static func ready(_ model: AmapToolModel) -> [TracePiece]? {
        guard !model.traced else { return [TracePiece(line: line(model.route), real: true)] }
        return known[key(model)]
    }

    static func line(_ points: [AmapCoordinate]) -> MKPolyline {
        let values = points.map(\.location)
        return MKPolyline(coordinates: values, count: values.count)
    }

    static func note(_ model: AmapToolModel, _ pieces: [TracePiece]) -> String {
        if model.traced { return "轨迹来自高德地图" }
        if pieces.count == 1, !pieces[0].real { return "虚线仅示意起终点" }
        return model.travel == nil ? "虚线按站点连接，公交走向仅供参考" : "轨迹由系统地图规划"
    }

    static func load(_ model: AmapToolModel) async -> [TracePiece] {
        if let pieces = ready(model) { return pieces }
        guard let from = model.route.first, let to = model.route.last, model.route.count > 1 else { return [] }
        let pieces: [TracePiece]
        var complete = true
        if let travel = model.travel {
            pieces = await road(from, to, travel, meters: model.meters).map { [TracePiece(line: $0, real: true)] } ?? []
        } else { (pieces, complete) = await transit(model, from, to) }
        guard !pieces.isEmpty else { return [TracePiece(line: line([from, to]), real: false)] }
        // 断网或限流时拼出的不完整轨迹不留，下次再试。
        guard !Task.isCancelled, complete else { return pieces }
        if known.count > 40 { known.removeAll() }
        known[key(model)] = pieces
        return pieces
    }

    private static func road(_ from: AmapCoordinate, _ to: AmapCoordinate, _ travel: MKDirectionsTransportType, meters: Double? = nil) async -> MKPolyline? {
        let request = MKDirections.Request()
        request.source = MKMapItem(location: CLLocation(latitude: from.latitude, longitude: from.longitude), address: nil)
        request.destination = MKMapItem(location: CLLocation(latitude: to.latitude, longitude: to.longitude), address: nil)
        request.transportType = travel
        request.requestsAlternateRoutes = meters != nil
        guard let routes = try? await MKDirections(request: request).calculate().routes else { return nil }
        let best = meters.flatMap { meters in routes.min { abs($0.distance - meters) < abs($1.distance - meters) } } ?? routes.first
        return best?.polyline
    }

    private static func stop(_ name: String, _ city: String, near: AmapCoordinate) async -> AmapCoordinate? {
        guard !name.isEmpty, !Task.isCancelled else { return nil }
        let place = AmapPlace(id: "stop:" + city, name: name, address: "", detail: "", coordinate: nil, photos: [])
        return await PlaceFinder.find(place, city: city, near: near)
    }

    /// 相邻两段共用一个换乘点，先用已有坐标，再按站名查找。找不到的换乘点跳过，前后直接相连。
    private static func transit(_ model: AmapToolModel, _ from: AmapCoordinate, _ to: AmapCoordinate) async -> ([TracePiece], Bool) {
        let legs = model.legs
        guard !legs.isEmpty else { return ([], false) }
        var stops: [AmapCoordinate?] = [from]
        for index in 1..<max(1, legs.count) {
            let before = legs[index - 1], after = legs[index]
            // 跨城时，最后一段铁路之后都在到达城市。
            let arrived = !legs[index...].contains { $0.kind == .rail }
            let city = arrived ? model.arrival : model.city, near = arrived ? to : from
            var point = before.end ?? after.start
            if point == nil { point = await stop(before.kind == .rail ? before.to : after.from, city, near: near) }
            if point == nil { point = await stop(before.kind == .rail ? after.from : before.to, city, near: near) }
            stops.append(point)
        }
        stops.append(to)
        // 首尾没有步行段时，铁路从车站而不是起终点开始。
        var pieces: [TracePiece] = []
        var last = from
        var skipped = false, complete = true
        for (index, leg) in legs.enumerated() {
            guard !Task.isCancelled else { return ([], false) }
            guard let next = stops[index + 1] else { skipped = true; complete = false; continue }
            defer { last = next; skipped = false }
            if !skipped, leg.kind != .rail, let path = await road(last, next, leg.kind == .walk ? .walking : .automobile) {
                pieces.append(TracePiece(line: path, real: true)); continue
            }
            if leg.kind != .rail { complete = false }
            var points = [last]
            if !skipped, leg.kind == .rail {
                if index == 0 { if let start = await stop(leg.from, model.city, near: from) { points.append(start) } else { complete = false } }
                // 途经站太多时均匀取几站，避免触发系统地图的限流。
                let step = max(1, Int((Double(leg.via.count) / 8).rounded(.up)))
                for name in stride(from: 0, to: leg.via.count, by: step).map({ leg.via[$0] }) {
                    if let point = await stop(name, model.city, near: last) { points.append(point) } else { complete = false }
                }
                if index == legs.count - 1 { if let end = await stop(leg.to, model.arrival, near: to) { points.append(end) } else { complete = false } }
            }
            pieces.append(TracePiece(line: line(points + [next]), real: false))
        }
        return (pieces, complete)
    }
}

/// 高德搜索工具只返回名称和地址。位置先取同一地点详情里的高德坐标，再按名称和地址向系统地图匹配，
/// 对不上的宁可不标。结果只留在内存。
@MainActor
private enum PlaceFinder {
    private static var known: [String: AmapCoordinate] = [:]
    private static var missing = Set<String>()

    private static func key(_ place: AmapPlace) -> String { place.id + "|" + place.name }

    /// 填入已知位置，返回仍需查找的序号。
    static func fill(_ model: inout AmapToolModel) -> [Int] {
        if known.count > 400 { known.removeAll(); missing.removeAll() }
        var pending: [Int] = []
        for index in model.places.indices {
            let id = key(model.places[index])
            if let point = model.places[index].coordinate { known[id] = point }
            else if let point = known[id] { model.places[index].coordinate = point }
            else if !missing.contains(id) { pending.append(index) }
        }
        return pending
    }

    static func find(_ place: AmapPlace, city: String, near: AmapCoordinate?) async -> AmapCoordinate? {
        let id = key(place)
        if let point = known[id] { return point }
        let request = MKLocalSearch.Request()
        request.naturalLanguageQuery = [city, place.name].filter { !$0.isEmpty }.joined(separator: " ")
        if let near { request.region = MKCoordinateRegion(center: near.location, latitudinalMeters: 60_000, longitudinalMeters: 60_000) }
        let items: [MKMapItem]
        do { items = try await MKLocalSearch(request: request).start().mapItems }
        catch {
            // 断网或限流时下次再试，只有确实没有结果才记住。
            if (error as? MKError)?.code == .placemarkNotFound { missing.insert(id) }
            return nil
        }
        let best = items.map { ($0, score($0, place)) }.max { $0.1 < $1.1 }
        guard let best, best.1 >= 0.75 else { missing.insert(id); return nil }
        let point = AmapCoordinate(longitude: best.0.location.coordinate.longitude, latitude: best.0.location.coordinate.latitude)
        known[id] = point
        return point
    }

    /// 名称相近即可采用。连锁店名称相似但不是同一家，这时要求地址也对得上。
    private static func score(_ item: MKMapItem, _ place: AmapPlace) -> Double {
        func plain(_ text: String) -> String { String(text.lowercased().filter { $0.isLetter || $0.isNumber }) }
        func pairs(_ text: String) -> Set<String> { Set(zip(text, text.dropFirst()).map { "\($0)\($1)" }) }
        let a = plain(item.name ?? ""), b = plain(place.name)
        guard !a.isEmpty, !b.isEmpty else { return 0 }
        // 高德给站点名加「(地铁站)」「(公交站)」，系统地图只写站名。
        if item.pointOfInterestCategory == .publicTransport,
           let stop = ["地铁站", "公交站"].first(where: { b.hasSuffix($0) }), a.replacingOccurrences(of: stop, with: "") == b.dropLast(stop.count) { return 1 }
        let x = pairs(a), y = pairs(b)
        let alike = a == b ? 1 : x.isEmpty || y.isEmpty ? 0 : 2 * Double(x.intersection(y).count) / Double(x.count + y.count)
        let street = plain(place.address), full = plain(item.address?.fullAddress ?? "")
        let sameStreet = street.count > 4 && full.contains(street)
        return alike + (sameStreet && alike >= 0.3 ? 0.5 : 0)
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

final class AmapToolCard: UIView {
    private var model: AmapToolModel
    private var pending: [Int] = []
    private var finding: Task<Void, Never>?
    private weak var mapFrame: UIView?
    private let source = UILabel()
    /// 用户点过地点后，地图停在所选位置，否则显示全部标记。
    private var chosen = false
    private let stack = UIStackView()
    private let map: AmapMap
    private let focus = UILabel()
    private let rail = UIScrollView()
    private let railStack = UIStackView()
    private var plans: [AmapToolModel] = []
    private var planButtons: [UIButton] = []
    private var planKey = ""
    private let itinerary = UILabel()
    private let distance = UILabel()
    private let duration = UILabel()
    /// 单元格复用后仍停在用户选过的方案。
    private static var picked: [String: Int] = [:]
    private var cards: [UIButton] = []
    private var images: [UIImageView] = []
    private var selected = 0
    private var imageTasks: [Task<Void, Never>] = []

    init?(tools: [Record]) {
        var plans = tools.count > 1 ? tools.flatMap(AmapToolModel.plans) : tools.first.map(AmapToolModel.plans) ?? []
        guard let first = plans.first else { return nil }
        // 重复查询得到的相同方案只留一个。
        var seen = Set<String>()
        plans = plans.filter { $0.kind != .route || seen.insert([$0.badge, $0.distance, $0.duration, $0.itinerary].joined(separator: "|")).inserted }
        planKey = tools.first.map(RouteCache.key) ?? ""
        var model = Self.picked[planKey].flatMap { plans.indices.contains($0) ? plans[$0] : nil } ?? first
        self.plans = plans
        pending = PlaceFinder.fill(&model)
        self.model = model
        map = AmapMap(model)
        super.init(frame: .zero)
        setup()
    }
    required init?(coder: NSCoder) { nil }
    var title: String { model.title }
    var detail: String { plans.count > 1 ? "\(plans.count) 个方案" : model.badge }
    var symbol: String {
        switch model.kind {
        case .route: "point.topleft.down.to.point.bottomright.curvepath"
        case .weather: "cloud.sun"
        case .place: "mappin.and.ellipse"
        }
    }
    deinit { imageTasks.forEach { $0.cancel() }; finding?.cancel() }

    private func setup() {
        stack.axis = .vertical; stack.spacing = 10
        stack.translatesAutoresizingMaskIntoConstraints = false
        addSubview(stack)
        NSLayoutConstraint.activate([
            stack.leadingAnchor.constraint(equalTo: leadingAnchor), stack.trailingAnchor.constraint(equalTo: trailingAnchor),
            stack.topAnchor.constraint(equalTo: topAnchor), stack.bottomAnchor.constraint(equalTo: bottomAnchor)
        ])
        switch model.kind {
        case .place: setupPlaces()
        case .route: setupRoute()
        case .weather: setupWeather()
        }
    }

    /// 卡片里的地图不接收手势，滑动时始终滚动对话。点一下全屏打开后再拖动和缩放。
    private func setupMap() {
        guard !map.annotations.isEmpty || !pending.isEmpty else { return }
        map.isUserInteractionEnabled = false
        let frame = UIButton(type: .custom)
        frame.layer.cornerRadius = 12; frame.layer.cornerCurve = .continuous; frame.clipsToBounds = true
        frame.accessibilityLabel = "地图"; frame.accessibilityHint = "全屏打开"
        frame.addAction(touchAction { [weak self] _ in self?.openMap() }, for: .touchUpInside)
        let glyph = UIImageView(image: UIImage(systemName: "arrow.up.left.and.arrow.down.right"))
        glyph.preferredSymbolConfiguration = .init(pointSize: 11, weight: .semibold); glyph.tintColor = .label; glyph.contentMode = .center
        let badge = UIVisualEffectView(effect: UIBlurEffect(style: .systemThinMaterial))
        badge.isUserInteractionEnabled = false; badge.layer.cornerRadius = 14; badge.clipsToBounds = true
        for (view, parent) in [(map as UIView, frame as UIView), (badge, frame), (glyph, badge.contentView)] {
            view.translatesAutoresizingMaskIntoConstraints = false; parent.addSubview(view)
        }
        NSLayoutConstraint.activate([
            frame.heightAnchor.constraint(equalToConstant: 200),
            map.leadingAnchor.constraint(equalTo: frame.leadingAnchor), map.trailingAnchor.constraint(equalTo: frame.trailingAnchor),
            map.topAnchor.constraint(equalTo: frame.topAnchor), map.bottomAnchor.constraint(equalTo: frame.bottomAnchor),
            badge.topAnchor.constraint(equalTo: frame.topAnchor, constant: 8), badge.trailingAnchor.constraint(equalTo: frame.trailingAnchor, constant: -8),
            badge.widthAnchor.constraint(equalToConstant: 28), badge.heightAnchor.constraint(equalToConstant: 28),
            glyph.centerXAnchor.constraint(equalTo: badge.centerXAnchor), glyph.centerYAnchor.constraint(equalTo: badge.centerYAnchor)
        ])
        stack.addArrangedSubview(frame)
        mapFrame = frame
        findPlaces()
    }

    private func findPlaces() {
        guard !pending.isEmpty else { return }
        source.font = .preferredFont(forTextStyle: .caption2); source.adjustsFontForContentSizeCategory = true
        source.textColor = .secondaryLabel; source.text = "正在查找位置…"
        stack.addArrangedSubview(source)
        finding = Task { [weak self, pending, city = model.city] in
            for index in pending {
                guard let place = self?.model.places[index] else { return }
                let near = self?.model.places.compactMap(\.coordinate).first
                let point = await PlaceFinder.find(place, city: city, near: near)
                guard !Task.isCancelled, let self else { return }
                guard let point else { continue }
                model.places[index].coordinate = point
                map.mark(index, model.places[index])
                if !chosen { map.showAll() } else if index == selected { map.focus(index) }
            }
            guard let self else { return }
            self.pending = []
            let found = !map.annotations.isEmpty
            if !found { source.text = "未找到位置" }
            describeSelection()
            if !found { mapFrame?.isHidden = true; resizeRow() }
        }
    }

    private func resizeRow() {
        var item = superview
        while let view = item, !(view is UITableView) { item = view.superview }
        (item as? UITableView)?.performBatchUpdates(nil)
    }

    private func openMap() {
        guard let host = hostPage, host.presentedViewController == nil else { return }
        let page = PageNavigation(rootViewController: AmapMapPage(model, selected: model.kind == .place && chosen ? selected : nil))
        page.modalPresentationStyle = .fullScreen
        host.present(page, animated: true)
    }

    private func setupPlaces() {
        setupMap()
        if map.annotations.isEmpty && model.places.isEmpty {
            let empty = UILabel(); empty.text = "暂无可定位坐标"; empty.textColor = .secondaryLabel; empty.textAlignment = .center; empty.heightAnchor.constraint(equalToConstant: 54).isActive = true; stack.addArrangedSubview(empty)
        }
        focus.numberOfLines = 2; focus.font = .preferredFont(forTextStyle: .subheadline); focus.adjustsFontForContentSizeCategory = true; focus.textColor = .label
        stack.addArrangedSubview(focus)
        if !model.places.isEmpty {
            let label = UILabel(); label.text = model.places.contains { !$0.photos.isEmpty } ? "店铺图片" : "地点"; label.font = .preferredFont(forTextStyle: .caption1); label.textColor = .secondaryLabel; stack.addArrangedSubview(label)
            rail.showsHorizontalScrollIndicator = false; rail.alwaysBounceHorizontal = true; rail.heightAnchor.constraint(equalToConstant: pictured ? 148 : 84).isActive = true
            railStack.axis = .horizontal; railStack.spacing = 10; railStack.translatesAutoresizingMaskIntoConstraints = false; rail.addSubview(railStack)
            NSLayoutConstraint.activate([railStack.leadingAnchor.constraint(equalTo: rail.contentLayoutGuide.leadingAnchor), railStack.trailingAnchor.constraint(equalTo: rail.contentLayoutGuide.trailingAnchor), railStack.topAnchor.constraint(equalTo: rail.contentLayoutGuide.topAnchor), railStack.bottomAnchor.constraint(equalTo: rail.contentLayoutGuide.bottomAnchor), railStack.heightAnchor.constraint(equalTo: rail.frameLayoutGuide.heightAnchor)])
            stack.addArrangedSubview(rail)
            for (index, place) in model.places.enumerated() { addPlaceCard(place, index: index) }
            selectPlace(0)
        }
    }

    /// 系统地图的结果没有图片，这时不留占位图。
    private var pictured: Bool { model.places.contains { !$0.photos.isEmpty } }

    private func addPlaceCard(_ place: AmapPlace, index: Int) {
        let button = UIButton(type: .system); button.backgroundColor = .tertiarySystemBackground; button.layer.cornerRadius = 12; button.clipsToBounds = true
        button.accessibilityLabel = [place.name, place.address].filter { !$0.isEmpty }.joined(separator: "，"); button.accessibilityHint = "地图移到这个地点"
        button.addAction(touchAction(.selection) { [weak self] _ in self?.chosen = true; self?.selectPlace(index) }, for: .touchUpInside)
        button.translatesAutoresizingMaskIntoConstraints = false; button.widthAnchor.constraint(equalToConstant: 156).isActive = true
        let image = UIImageView(image: UIImage(systemName: "photo")); image.tintColor = .secondaryLabel; image.contentMode = .scaleAspectFill; image.backgroundColor = .systemGray5; image.clipsToBounds = true; image.translatesAutoresizingMaskIntoConstraints = false
        let title = UILabel(); title.text = place.name; title.font = .preferredFont(forTextStyle: .footnote); title.numberOfLines = 2; title.adjustsFontForContentSizeCategory = true; title.translatesAutoresizingMaskIntoConstraints = false
        let address = UILabel(); address.text = place.address; address.font = .preferredFont(forTextStyle: .caption1); address.textColor = .secondaryLabel; address.numberOfLines = 2; address.translatesAutoresizingMaskIntoConstraints = false
        image.isHidden = !pictured
        button.addSubview(image); button.addSubview(title); button.addSubview(address)
        NSLayoutConstraint.activate([image.leadingAnchor.constraint(equalTo: button.leadingAnchor), image.trailingAnchor.constraint(equalTo: button.trailingAnchor), image.topAnchor.constraint(equalTo: button.topAnchor), image.heightAnchor.constraint(equalToConstant: pictured ? 78 : 2), title.leadingAnchor.constraint(equalTo: button.leadingAnchor, constant: 8), title.trailingAnchor.constraint(equalTo: button.trailingAnchor, constant: -8), title.topAnchor.constraint(equalTo: image.bottomAnchor, constant: 6), address.leadingAnchor.constraint(equalTo: title.leadingAnchor), address.trailingAnchor.constraint(equalTo: title.trailingAnchor), address.topAnchor.constraint(equalTo: title.bottomAnchor, constant: 2), address.bottomAnchor.constraint(lessThanOrEqualTo: button.bottomAnchor, constant: -6)])
        railStack.addArrangedSubview(button); cards.append(button); images.append(image)
        guard let url = place.photos.first else { return }
        imageTasks.append(Task { [weak image] in
            guard let picture = await OnlineImage.load(url), !Task.isCancelled else { return }
            image?.image = picture.image
        })
    }

    private func selectPlace(_ index: Int) {
        guard model.places.indices.contains(index) else { return }
        selected = index
        for (offset, card) in cards.enumerated() {
            card.layer.borderWidth = offset == index ? 2 : 0
            card.layer.borderColor = UIColor.systemBlue.cgColor
            card.accessibilityTraits = offset == index ? [.button, .selected] : .button
        }
        describeSelection()
        guard chosen else { return }
        rail.scrollRectToVisible(cards[index].frame.insetBy(dx: -12, dy: 0), animated: !UIAccessibility.isReduceMotionEnabled)
        map.focus(index)
    }

    private func describeSelection() {
        guard model.places.indices.contains(selected) else { return }
        let place = model.places[selected]
        // 始终占两行，切换地点时卡片高度不变。
        focus.text = "\(selected + 1)  ·  \(place.name)\n" + (place.address.nilIfEmpty ?? " ")
        guard pending.isEmpty, !map.annotations.isEmpty else { return }
        source.text = place.coordinate == nil ? "未找到这个地点的位置" : "部分位置由系统地图匹配"
    }

    private func setupRoute() {
        if plans.count > 1 { setupPlans() }
        setupMap()
        let summary = UIStackView(); summary.spacing = 8; summary.alignment = .center
        let origin = UILabel(); origin.text = "●  \(model.origin)"; origin.textColor = .systemGreen; origin.numberOfLines = 1
        let arrow = UILabel(); arrow.text = "→"; arrow.textColor = .secondaryLabel
        let destination = UILabel(); destination.text = "●  \(model.destination)"; destination.textColor = .systemRed; destination.numberOfLines = 1
        summary.addArrangedSubview(origin); summary.addArrangedSubview(arrow); summary.addArrangedSubview(destination); summary.addArrangedSubview(UIView())
        // 没有地名时地图上的起终标记已经够清楚。
        if model.origin != "起点" || model.destination != "终点" { stack.addArrangedSubview(summary) }
        itinerary.font = .preferredFont(forTextStyle: .footnote); itinerary.adjustsFontForContentSizeCategory = true; itinerary.numberOfLines = 0
        stack.addArrangedSubview(itinerary)
        let stats = UIStackView(); stats.spacing = 8; stats.distribution = .fillEqually
        for (valueLabel, label) in [(distance, "距离"), (duration, "预计用时")] {
            let pill = UIStackView(); pill.axis = .vertical; pill.spacing = 2; pill.isLayoutMarginsRelativeArrangement = true; pill.directionalLayoutMargins = .init(top: 8, leading: 10, bottom: 8, trailing: 10); pill.backgroundColor = .tertiarySystemBackground; pill.layer.cornerRadius = 12
            valueLabel.font = .preferredFont(forTextStyle: .headline); valueLabel.adjustsFontForContentSizeCategory = true; let labelView = UILabel(); labelView.text = label; labelView.font = .preferredFont(forTextStyle: .caption1); labelView.textColor = .secondaryLabel; pill.addArrangedSubview(valueLabel); pill.addArrangedSubview(labelView); stats.addArrangedSubview(pill)
        }
        stack.addArrangedSubview(stats)
        if model.route.count > 1 {
            source.font = .preferredFont(forTextStyle: .caption2); source.adjustsFontForContentSizeCategory = true
            source.textColor = .secondaryLabel; source.text = "正在读取轨迹…"
            stack.addArrangedSubview(source)
            stack.addArrangedSubview(navigationButton())
            map.settled = { [weak self] note in self?.source.text = note }
        }
        describePlan()
    }

    /// 同一次出行的多个方案共用一张地图，点选后只换内容。
    private func setupPlans() {
        rail.showsHorizontalScrollIndicator = false
        railStack.axis = .horizontal; railStack.spacing = 8; railStack.translatesAutoresizingMaskIntoConstraints = false; rail.addSubview(railStack)
        NSLayoutConstraint.activate([
            railStack.leadingAnchor.constraint(equalTo: rail.contentLayoutGuide.leadingAnchor), railStack.trailingAnchor.constraint(equalTo: rail.contentLayoutGuide.trailingAnchor),
            railStack.topAnchor.constraint(equalTo: rail.contentLayoutGuide.topAnchor), railStack.bottomAnchor.constraint(equalTo: rail.contentLayoutGuide.bottomAnchor),
            rail.frameLayoutGuide.heightAnchor.constraint(equalTo: railStack.heightAnchor)
        ])
        for (index, plan) in plans.enumerated() {
            let same = plans.filter { $0.badge == plan.badge }.count
            let order = plans[...index].filter { $0.badge == plan.badge }.count
            var style = UIButton.Configuration.plain()
            style.title = same > 1 ? "\(plan.badge) \(order)" : plan.badge
            style.subtitle = plan.duration.nilIfEmpty
            style.titlePadding = 1
            style.baseForegroundColor = .label
            style.contentInsets = .init(top: 7, leading: 12, bottom: 7, trailing: 12)
            style.background.backgroundColor = .tertiarySystemBackground
            style.background.cornerRadius = 12
            style.titleTextAttributesTransformer = .init { var text = $0; text.font = .preferredFont(forTextStyle: .footnote); return text }
            style.subtitleTextAttributesTransformer = .init { var text = $0; text.font = .preferredFont(forTextStyle: .caption1); text.foregroundColor = .secondaryLabel; return text }
            let button = UIButton(configuration: style)
            button.addAction(touchAction(.selection) { [weak self] _ in self?.selectPlan(index) }, for: .touchUpInside)
            railStack.addArrangedSubview(button); planButtons.append(button)
        }
        stack.addArrangedSubview(rail)
    }

    private func selectPlan(_ index: Int) {
        if Self.picked.count > 200 { Self.picked.removeAll() }
        Self.picked[planKey] = index
        model = plans[index]
        source.text = "正在读取轨迹…"
        describePlan()
        map.show(model)
        rail.scrollRectToVisible(planButtons[index].frame.insetBy(dx: -12, dy: 0), animated: !UIAccessibility.isReduceMotionEnabled)
        resizeRow()
    }

    private func describePlan() {
        let chosen = Self.picked[planKey].flatMap { plans.indices.contains($0) ? $0 : nil } ?? 0
        for (index, button) in planButtons.enumerated() {
            button.configuration?.background.strokeWidth = index == chosen ? 2 : 0
            button.configuration?.background.strokeColor = .systemBlue
            button.accessibilityTraits = index == chosen ? [.button, .selected] : .button
        }
        itinerary.text = model.itinerary; itinerary.isHidden = model.itinerary.isEmpty
        distance.text = model.distance; distance.superview?.isHidden = model.distance.isEmpty
        duration.text = model.duration; duration.superview?.isHidden = model.duration.isEmpty
    }

    private func navigationButton() -> UIButton {
        var style = UIButton.Configuration.filled()
        style.title = "用高德地图导航"
        style.image = icon("location.fill")
        style.imagePadding = 6
        style.preferredSymbolConfigurationForImage = .init(textStyle: .footnote)
        style.cornerStyle = .capsule
        style.baseBackgroundColor = .label
        style.baseForegroundColor = .systemBackground
        let button = UIButton(configuration: style)
        button.accessibilityHint = "离开 Coda，打开高德地图"
        button.addAction(touchAction { [weak self] _ in self?.navigate() }, for: .touchUpInside)
        return button
    }

    /// 带着起终点和出行方式打开高德地图的路线页。没装高德时改用它的网页版。
    private func navigate() {
        guard let from = model.route.first, let to = model.route.last else { return }
        let (app, web) = switch model.travel {
        case .walking?: ("2", "walk")
        case .cycling?: ("3", "ride")
        case nil: ("1", "bus")
        default: ("0", "car")
        }
        func link(_ base: String, _ items: [(String, String)]) -> URL? {
            var parts = URLComponents(string: base)
            parts?.queryItems = items.map { URLQueryItem(name: $0.0, value: $0.1) }
            return parts?.url
        }
        // 坐标已经是高德坐标系，dev=0 表示不再转换。
        let native = link("iosamap://path", [
            ("sourceApplication", "Coda"), ("slat", "\(from.latitude)"), ("slon", "\(from.longitude)"), ("sname", model.origin),
            ("dlat", "\(to.latitude)"), ("dlon", "\(to.longitude)"), ("dname", model.destination), ("dev", "0"), ("t", app)
        ])
        func place(_ point: AmapCoordinate, _ name: String) -> String {
            "\(point.longitude),\(point.latitude),\(name.replacingOccurrences(of: ",", with: " "))"
        }
        let page = link("https://uri.amap.com/navigation", [
            ("from", place(from, model.origin)), ("to", place(to, model.destination)), ("mode", web), ("src", "Coda"), ("callnative", "0")
        ])
        guard let native else { return }
        UIApplication.shared.open(native) { opened in
            if !opened, let page { UIApplication.shared.open(page) }
        }
    }

    @objc private func openWeather() {
        guard let host = hostPage, host.presentedViewController == nil else { return }
        host.sheet(WeatherPage(model.weatherPlace, report: model.report), medium: true)
    }

    override func accessibilityActivate() -> Bool {
        guard model.kind == .weather else { return super.accessibilityActivate() }
        openWeather(); return true
    }

    private func setupWeather() {
        addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(openWeather)))
        isAccessibilityElement = true; accessibilityTraits.insert(.button); accessibilityHint = "查看天气详情"
        accessibilityLabel = ([[model.weather, model.weatherPlace].filter { !$0.isEmpty }.joined(separator: " · ")]
            + model.forecasts.map { "\($0.day) \($0.weather) \($0.temperature)" } + [model.credit.isEmpty ? "" : "数据来自 " + model.credit])
            .filter { !$0.isEmpty }.joined(separator: "，")
        let current = UILabel(); current.text = [model.weather, model.weatherPlace].filter { !$0.isEmpty }.joined(separator: " · "); current.font = .preferredFont(forTextStyle: .title3); current.adjustsFontForContentSizeCategory = true; stack.addArrangedSubview(current)
        guard !model.forecasts.isEmpty else { return }
        rail.showsHorizontalScrollIndicator = false; rail.alwaysBounceHorizontal = true; rail.heightAnchor.constraint(equalToConstant: 96).isActive = true; railStack.axis = .horizontal; railStack.spacing = 8; railStack.translatesAutoresizingMaskIntoConstraints = false; rail.addSubview(railStack)
        NSLayoutConstraint.activate([railStack.leadingAnchor.constraint(equalTo: rail.contentLayoutGuide.leadingAnchor), railStack.trailingAnchor.constraint(equalTo: rail.contentLayoutGuide.trailingAnchor), railStack.topAnchor.constraint(equalTo: rail.contentLayoutGuide.topAnchor), railStack.bottomAnchor.constraint(equalTo: rail.contentLayoutGuide.bottomAnchor), railStack.heightAnchor.constraint(equalTo: rail.frameLayoutGuide.heightAnchor)])
        stack.addArrangedSubview(rail)
        for forecast in model.forecasts {
            let card = UIStackView(); card.axis = .vertical; card.spacing = 3; card.isLayoutMarginsRelativeArrangement = true; card.directionalLayoutMargins = .init(top: 8, leading: 10, bottom: 8, trailing: 10); card.backgroundColor = .tertiarySystemBackground; card.layer.cornerRadius = 12; card.widthAnchor.constraint(equalToConstant: 126).isActive = true
            let day = UILabel(); day.text = forecast.day; day.font = .preferredFont(forTextStyle: .caption1); let weather = UILabel(); weather.text = forecast.weather; weather.font = .preferredFont(forTextStyle: .footnote); let temperature = UILabel(); temperature.text = forecast.temperature; temperature.font = .preferredFont(forTextStyle: .caption1); temperature.textColor = .secondaryLabel; card.addArrangedSubview(day); card.addArrangedSubview(weather); card.addArrangedSubview(temperature); railStack.addArrangedSubview(card)
        }
        guard !model.credit.isEmpty else { return }
        source.font = .preferredFont(forTextStyle: .caption2); source.adjustsFontForContentSizeCategory = true
        source.textColor = .secondaryLabel; source.text = "数据来自 " + model.credit
        stack.addArrangedSubview(source)
    }
}

/// 卡片和全屏页共用的地图，标记与路线只由工具结果决定。
private final class AmapMap: MKMapView, MKMapViewDelegate {
    private var model: AmapToolModel
    private var tracing: Task<Void, Never>?
    /// 等地图有了尺寸并在屏幕上再画。过早加入的线会被系统地图丢掉。
    private var waiting: [TracePiece]?
    private var dashed = Set<ObjectIdentifier>()
    var settled: ((String) -> Void)?

    init(_ model: AmapToolModel) {
        self.model = model
        super.init(frame: .zero)
        delegate = self; mapType = .standard; showsScale = true
        isRotateEnabled = false; isPitchEnabled = false
        show(model)
    }
    required init?(coder: NSCoder) { nil }

    deinit { tracing?.cancel() }

    func show(_ model: AmapToolModel) {
        self.model = model
        tracing?.cancel(); waiting = nil; dashed.removeAll()
        removeOverlays(overlays); removeAnnotations(annotations)
        let marks: [AmapAnnotation]
        if model.kind == .route {
            let ends = model.route.count > 1 ? [model.route[0], model.route[model.route.count - 1]] : model.route
            marks = ends.enumerated().map { AmapAnnotation(index: $0, title: $0 == 0 ? "起点" : "终点", coordinate: $1.location) }
        } else {
            marks = model.places.enumerated().compactMap { index, place in
                place.coordinate.map { AmapAnnotation(index: index, title: place.name, coordinate: $0.location) }
            }
        }
        addAnnotations(marks)
        showAll()
        guard model.kind == .route, model.route.count > 1 else { return }
        tracing = Task { [weak self] in
            let pieces = await RouteTrace.load(model)
            guard !Task.isCancelled, let self else { return }
            waiting = pieces
            draw()
            settled?(RouteTrace.note(model, pieces))
        }
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        draw()
    }
    override func didMoveToWindow() {
        super.didMoveToWindow()
        draw()
    }

    private func draw() {
        guard let pieces = waiting, window != nil, bounds.width > 0, bounds.height > 0 else { return }
        waiting = nil
        dashed = Set(pieces.filter { !$0.real }.map { ObjectIdentifier($0.line) })
        addOverlays(pieces.map(\.line))
        showAll()
    }

    func showAll() {
        if !overlays.isEmpty {
            setVisibleMapRect(overlays.reduce(MKMapRect.null) { $0.union($1.boundingMapRect) }, edgePadding: .init(top: 44, left: 32, bottom: 32, right: 32), animated: false)
        } else { showAnnotations(annotations, animated: false) }
    }

    func mark(_ index: Int, _ place: AmapPlace) {
        guard let point = place.coordinate else { return }
        addAnnotation(AmapAnnotation(index: index, title: place.name, coordinate: point.location))
    }

    /// 滑到某个地点并突出它的标记。离得太远时拉近到能看清周边街道。
    func focus(_ index: Int, animated: Bool = !UIAccessibility.isReduceMotionEnabled) {
        for other in selectedAnnotations where (other as? AmapAnnotation)?.index != index { deselectAnnotation(other, animated: animated) }
        guard let mark = annotations.compactMap({ $0 as? AmapAnnotation }).first(where: { $0.index == index }) else { return }
        if region.span.latitudeDelta > 0.03 || region.span.longitudeDelta > 0.03 {
            setRegion(MKCoordinateRegion(center: mark.coordinate, latitudinalMeters: 900, longitudinalMeters: 900), animated: animated)
        } else { setCenter(mark.coordinate, animated: animated) }
        selectAnnotation(mark, animated: animated)
    }

    func mapView(_ mapView: MKMapView, viewFor annotation: MKAnnotation) -> MKAnnotationView? {
        guard let annotation = annotation as? AmapAnnotation else { return nil }
        let view = MKMarkerAnnotationView(annotation: annotation, reuseIdentifier: "amap-marker")
        let route = model.kind == .route
        view.glyphText = route ? (annotation.index == 0 ? "起" : "终") : "\(annotation.index + 1)"
        view.displayPriority = .required
        view.markerTintColor = route && annotation.index > 0 ? .systemRed : .systemBlue
        return view
    }

    func mapView(_ mapView: MKMapView, rendererFor overlay: MKOverlay) -> MKOverlayRenderer {
        guard let polyline = overlay as? MKPolyline else { return MKOverlayRenderer(overlay: overlay) }
        let renderer = MKPolylineRenderer(polyline: polyline)
        let real = !dashed.contains(ObjectIdentifier(polyline))
        renderer.strokeColor = real || dashed.count < overlays.count ? .systemBlue : .secondaryLabel; renderer.lineWidth = real ? 5 : 3
        renderer.lineDashPattern = real ? nil : [7, 6]
        renderer.lineJoin = .round; renderer.lineCap = real ? .round : .butt
        return renderer
    }
}

private final class AmapMapPage: UIViewController {
    private let map: AmapMap
    private let selected: Int?
    private var placed = false

    init(_ model: AmapToolModel, selected: Int?) {
        map = AmapMap(model)
        self.selected = selected
        super.init(nibName: nil, bundle: nil)
        title = model.title
        map.showsCompass = true
    }
    required init?(coder: NSCoder) { nil }

    override func loadView() { view = map }
    override func viewDidLoad() {
        super.viewDidLoad()
        navigationItem.leftBarButtonItem = UIBarButtonItem(systemItem: .close, primaryAction: touchAction { [weak self] _ in self?.dismiss(animated: true) })
    }
    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        guard !placed, view.bounds.width > 0 else { return }
        placed = true
        map.showAll()
        if let selected { map.focus(selected, animated: false) }
    }
}

/// 对话刷新很频繁，路线结果只解析一次。
private enum RouteCache {
    private final class Entry { let model: AmapToolModel?; init(_ model: AmapToolModel?) { self.model = model } }
    nonisolated(unsafe) private static let known = NSCache<NSString, Entry>()

    /// 有的供应商在每个会话里都从 call_0 编号，连同参数和结果长度区分。
    static func key(_ call: Record) -> String {
        let size = (call["result"] as? String)?.utf8.count ?? 0
        return "\(call.text("id"))|\(call.text("name"))|\(call["args"].map { String(describing: $0) } ?? "")|\(size)"
    }

    static func model(_ call: Record) -> AmapToolModel? {
        guard call["result"] != nil else { return AmapToolModel(call) }
        let id = key(call) as NSString
        if let entry = known.object(forKey: id) { return entry.model }
        let entry = Entry(AmapToolModel(call))
        known.setObject(entry, forKey: id)
        return entry.model
    }

    /// 高德工具一眼可认，其他工具要读结果，每个结果只读一次。
    static func supports(_ call: Record) -> Bool { call.text("name").hasPrefix("mcp_maps_") || model(call) != nil }
}

struct Line {
    enum Removal: Equatable {
        case entry(String)
        case reply(String)
    }
    var calls: [Record] = []
    var removal: Removal?
    /// 这条回复所答的用户消息，分叉时按它定位。
    var answers: String?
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
    /// 用户自己发出的附件，卡片靠右。
    var mine = false
    /// 连续工具合成一张卡时的各步，只在显示时合并，`lines` 保持逐条。
    var steps: [Line] = []
    /// 同一轮里已有回复显示过头像。
    var continued = false
    /// 同一次出行的多个路线查询，合成一张可切换的卡。
    var isTrip = false
    /// 内核的过程提示（压缩、审查、命令、警告等）属于哪一种，空串表示电脑没有说明；不是提示时为 nil。
    var notice: String?
    /// 内核交出的计划的编号，空串表示电脑没有给；不是计划时为 nil。
    var plan: String?

    /// 本轮里起终点相同的路线收到第一张卡里，`calls` 依次保留各次查询。
    private static func trips(_ lines: [Line]) -> [Line] {
        func planned(_ line: Line) -> Bool { line.name.contains("direction_") || line.name == "planRoute" }
        guard lines.contains(where: planned) else { return lines }
        var result: [Line] = []
        var open: [(at: Int, model: AmapToolModel)] = []
        for line in lines {
            if line.role == "user" { open.removeAll() }
            guard line.role == "tool", line.note == "success", planned(line) else { result.append(line); continue }
            for (index, call) in line.calls.enumerated() {
                let model = RouteCache.model(call)
                if let model, let known = open.first(where: { $0.model.sameTrip(model) }) {
                    result[known.at].calls.append(call)
                    result[known.at].isTrip = true
                    continue
                }
                var row = line
                row.calls = [call]
                if index > 0 { row.id += ":\(index)" }
                result.append(row)
                if let model { open.append((result.count - 1, model)) }
            }
        }
        return result
    }

    /// 相邻的工具调用收成一张卡。地图、路线和天气有自己的画面，仍单独显示。
    static func grouped(_ lines: [Line]) -> [Line] {
        var result: [Line] = []
        var run: [Line] = []
        func close() {
            defer { run.removeAll() }
            guard run.count > 1, let first = run.first, let last = run.last else { result += run; return }
            let count = run.reduce(0) { $0 + max(1, $1.calls.count) }
            let failed = run.filter { $0.note == "error" }.count
            let current = run.last { $0.note == "running" }
            let clean = run.allSatisfy { $0.note == "success" }
            var names: [String] = []
            for step in run where !names.contains(step.text) { names.append(step.text) }
            var card = Line(current?.text ?? "\(clean ? "已完成" : "已执行") \(count) 步", role: "tool", id: "steps:" + first.id,
                            note: current == nil ? last.note : "running")
            card.name = current == nil ? names.joined(separator: "、") : "第 \(count) 步"
            if failed > 0, current == nil, last.note != "error" { card.name = "\(failed) 步失败 · " + card.name }
            card.steps = run
            card.calls = run.flatMap(\.calls)
            result.append(card)
        }
        for line in trips(lines) {
            let shown = line.note == "success" && line.calls.last.map(RouteCache.supports) == true
            if line.role == "tool", !shown { run.append(line) } else { close(); result.append(line) }
        }
        close()
        return result
    }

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
                let kernelName = ["codex": "Codex", "codexCoda": "Codex · Coda 模型", "agy": "Antigravity", "dsh": "DeepSeek Harness"][message.text("kernel")]
                result.append(Line(text, role: role, name: speaker.text("name", message.text("name", kernelName ?? "")),
                                   id: id, note: reply.text("preview", reply.text("text")),
                                   reference: reply.text("id").nilIfEmpty,
                                   avatar: portraits[speaker.text("file")] ?? speaker.text("avatar").nilIfEmpty))
                result[result.count - 1].kernel = message.text("kernel").nilIfEmpty
                if message.flag("plan") {
                    result[result.count - 1].plan = message.text("planId")
                    result[result.count - 1].name = "计划"
                }
                if message.flag("queued") { result[result.count - 1].note = "排队中" }
            }
            var consecutive = false
            for (index, part) in parts.enumerated() {
                guard part.text("type") == "tool" else { consecutive = false; continue }
                let tool = part.object("tool")
                let q = tool.object("question")
                if !q.isEmpty && !q.flag("answered") && tool.text("status") == "running" {
                    consecutive = false
                    var row = Line.prompt(q)
                    // 生成媒体要花额度，选模型前先看到要生成什么。
                    if q.flag("modelChoice"), let prompt = tool.object("args").text("prompt", tool.object("args").object("input").text("prompt")).nilIfEmpty {
                        row.text += "\n" + prompt.prefix(300)
                    }
                    result.append(row)
                } else if tool.text("name") == "notice", tool.text("notice") != "hook" {
                    consecutive = false
                    result.append(.notice(tool, id: "\(id):notice:\(tool.text("id", String(index)))"))
                } else if !tool.text("name").isEmpty {
                    let title = toolTitle(tool)
                    let status = tool.text("status")
                    if status == "success", q.isEmpty, consecutive, let last = result.last,
                       last.name == tool.text("name"), last.text == title {
                        result[result.count - 1].calls.append(tool)
                    } else {
                        consecutive = status == "success" && q.isEmpty
                        let callId = tool.text("id", part.text("id", String(index)))
                        let name = tool.text("name") == "notice" ? "hook" : tool.text("name")
                        var row = Line(title, role: "tool", name: name, id: "\(id):tool:\(callId)", note: status)
                        row.calls = [tool]
                        result.append(row)
                    }
                } else {
                    consecutive = false
                }
            }
            for (index, file) in message.rows("attachments").enumerated() {
                var row = Line(file.text("name", "附件"), role: "file", id: "\(id):file:\(index)", file: file)
                row.mine = role == "user"
                result.append(row)
            }
            if let error = message.text("error").nilIfEmpty { result.append(Line(error, role: "error", id: "\(id):error")) }
            if role == "assistant", let reply = message.text("replyTo").nilIfEmpty {
                for i in result.indices where result[i].role == "assistant" { result[i].answers = reply }
            }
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

    /// 过程提示各占一行，回合失败的原因用报错卡。钩子随工具步骤一起显示，不在这里。
    private static func notice(_ tool: Record, id: String) -> Line {
        let kind = tool.text("notice")
        var row = Line(tool.text("title"), role: kind == "error" ? "error" : "notice", id: id, note: tool.text("status"))
        row.notice = kind
        if tool.flag("detail") { row.calls = [tool] }
        return row
    }

    static func prompt(_ q: Record) -> Line {
        let title = q.text("title", q.flag("permission") ? "需要授权" : "需要回答")
        let note = q.text("memberName", q.text("agent").nilIfEmpty.map { "子代理「\($0)」" } ?? "")
        return Line(q.text("question", q.text("message", title)), role: "question", name: title,
                    id: q.text("callId", UUID().uuidString), note: note, question: q)
    }
}

extension Line {
    /// 工具、过程提示、提问、附件、报错和搜索切换提示共用 `MessageCardCell`，其余为气泡。
    var isCard: Bool { question != nil || ["tool", "notice", "file", "error", "codaSearch"].contains(role) }

    var markdownSource: String? {
        guard question == nil, file == nil, !text.isEmpty,
              ["user", "assistant", "text", "member"].contains(role) else { return nil }
        return text
    }
}

private let toolNames: [String: String] = [
    "currentLocation": "读取当前位置", "nearbyPlaces": "查找附近地点", "planRoute": "规划路线", "localWeather": "查询天气",
    "web_fetch": "读取网页", "web_search": "搜索网页", "read": "读取文件", "write": "写入文件", "edit": "编辑文件", "ls": "列出目录",
    "grep": "搜索内容", "memory": "记忆", "glob": "查找文件", "bash": "运行命令", "downloadImage": "下载图片", "askUser": "向你提问",
    "loadTools": "展开工具", "biliEyes": "查看 B 站内容", "docInspect": "查看文档结构", "docRead": "阅读文档", "docRender": "渲染文档页面",
    "docCreate": "创建文档", "docEdit": "编辑文档", "docProposeChanges": "提出修改建议", "generateImage": "生成图片",
    "generateVideo": "生成视频", "generateAudio": "生成语音", "generateMusic": "生成音乐", "listMediaModels": "查看可用模型",
    "getMediaStatus": "查询生成进度", "getMusicStatus": "查询音乐进度", "webfetch": "读取网页", "websearch": "搜索网页", "multiedit": "编辑文件",
    "notebookedit": "编辑笔记本", "task": "子代理", "agent": "子代理", "todowrite": "更新待办", "askuserquestion": "向你提问",
    "skill": "使用技能", "toolsearch": "查找工具", "subagenthandback": "交回结果",
    // 内核自己的工具，名称按小写比对，说法与桌面 `modules/harness/src/rows/toolMeta.ts` 一致。
    "shell": "运行命令", "exec_command": "运行命令", "run_command": "运行命令", "write_stdin": "向终端写入", "apply_patch": "编辑文件",
    "read_file": "读取文件", "view_file": "读取文件", "write_file": "写入文件", "write_to_file": "写入文件", "edit_file": "编辑文件",
    "replace_file_content": "编辑文件", "multi_replace_file_content": "编辑文件", "list_dir": "列出目录", "find_by_name": "查找文件",
    "grep_search": "搜索内容", "read_url_content": "读取网页", "search_web": "搜索网页", "view_image": "查看图片",
    "read_image": "查看图片", "image_generation": "生成图片", "subagent": "子代理", "subagent_fork": "子代理",
    "invoke_subagent": "子代理", "spawnagent": "子代理", "spawn_agent": "子代理", "subagentactivity": "子代理", "wait": "等待子代理",
    "wait_agent": "等待子代理", "resumeagent": "恢复子代理", "resume_agent": "恢复子代理", "closeagent": "关闭子代理",
    "close_agent": "关闭子代理", "interruptagent": "中断子代理", "interrupt_agent": "中断子代理", "listagents": "列出子代理",
    "list_agents": "列出子代理", "sendinput": "追加输入", "send_input": "追加输入", "sendmessage": "发送消息", "send_message": "发送消息",
    "followuptask": "追加任务", "workflow": "工作流", "run_workflow": "工作流", "waitforresult": "等待结果", "sleep": "等待",
    "job_list": "后台任务", "manage_task": "后台任务", "job_output": "后台输出", "job_kill": "停止后台任务", "create_goal": "设定目标",
    "get_goal": "查看目标", "update_goal": "更新目标", "enterplanmode": "进入计划", "exitplanmode": "提交计划",
    "exit_plan_mode": "提交计划", "todo_write": "更新待办", "update_plan": "更新待办", "update_steps": "更新待办",
    "contextcompaction": "压缩上下文", "ask_user_question": "向你提问", "request_user_input": "向你提问",
    "request_permissions": "申请权限", "list_resources": "列出资源", "list_mcp_resources": "列出资源", "read_resource": "读取资源",
    "read_mcp_resource": "读取资源"
]

func toolTitle(_ tool: Record) -> String {
    let name = tool.text("name")
    let title = tool.text("title", name)
    guard title == name else { return title }
    if name.hasPrefix("mcp_") {
        // MCP 工具名带服务前缀和去重后缀，都不是给人看的。
        if name.hasPrefix("mcp__"), let last = name.components(separatedBy: "__").last?.nilIfEmpty {
            return toolNames[last] ?? last.replacingOccurrences(of: "_", with: " ")
        }
        let plain = name.dropFirst(4).replacingOccurrences(of: "_[0-9a-f]{8,}$", with: "", options: .regularExpression)
        if plain.hasPrefix("maps_") {
            if plain.contains("weather") { return "查询天气" }
            if plain.contains("direction") || plain.contains("distance") { return "规划路线" }
            return plain.contains("geo") ? "解析地址" : "搜索地点"
        }
        return plain.replacingOccurrences(of: "_", with: " ")
    }
    return toolNames[name] ?? toolNames[name.lowercased()] ?? name
}

final class Bubble: UITableViewCell, UITextViewDelegate {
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
    /// 未折叠的消息全文。
    private(set) var messageText = ""
    /// 过长的用户消息默认只显示开头，由页面记住展开状态。
    var toggleFold: (() -> Void)?
    private let foldButton = UIButton(configuration: .plain())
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
        foldButton.configuration?.buttonSize = .small
        foldButton.configuration?.contentInsets = .init(top: 8, leading: 0, bottom: 4, trailing: 12)
        foldButton.configuration?.imagePadding = 4
        foldButton.configuration?.preferredSymbolConfigurationForImage = .init(textStyle: .caption1)
        foldButton.contentHorizontalAlignment = .leading
        foldButton.tintColor = .onBrandContainer
        foldButton.addAction(touchAction { [weak self] _ in self?.toggleFold?() }, for: .touchUpInside)
        stack.addArrangedSubview(foldButton)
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

    /// 会话文件夹里的文件由应用自己打开，其余网址照常交给系统。
    func textView(_ textView: UITextView, primaryActionFor textItem: UITextItem, defaultAction: UIAction) -> UIAction? {
        guard case .link(let url) = textItem.content, let path = WorkFile.path(url) else { return defaultAction }
        return touchAction { [weak self] _ in
            (self?.hostPage as? ConversationPage)?.openFile(["path": path, "name": (path as NSString).lastPathComponent, "message": self?.messageText ?? ""])
        }
    }

    static func folds(_ line: Line) -> Bool {
        line.role == "user" && (line.text.utf16.count > 700 || line.text.utf8.lazy.filter { $0 == 10 }.count > 16)
    }

    private static func excerpt(_ text: String) -> String {
        let head = text.split(separator: "\n", maxSplits: 10, omittingEmptySubsequences: false).prefix(10).joined(separator: "\n")
        return String(head.prefix(400)).trimmingCharacters(in: .whitespacesAndNewlines) + "…"
    }

    func apply(_ line: Line, defaultAvatar: String, portraits: BotPortraits?, unfolded: Bool) {
        let mine = line.role == "user"
        let folds = Self.folds(line)
        foldButton.isHidden = !folds
        if folds {
            foldButton.configuration?.title = unfolded ? "收起" : "展开全文"
            foldButton.configuration?.image = UIImage(systemName: unfolded ? "chevron.up" : "chevron.down")
        }
        let secondary = line.role == "thinking"
        if position != mine {
            position = mine
            leading.isActive = false
            trailing.isActive = false
            (mine ? trailing : leading).isActive = true
            let effect = UIGlassEffect(style: .regular)
            if mine { effect.tintColor = .brandContainer }
            glass.effect = effect
            let end: CGFloat = mine ? 7 : 21
            glass.cornerConfiguration = .corners(topLeftRadius: .fixed(21), topRightRadius: .fixed(21),
                                                bottomLeftRadius: .fixed(mine ? 21 : 7), bottomRightRadius: .fixed(end))
        }
        label.text = line.name
        label.isHidden = line.name.isEmpty
        if line.reference?.nilIfEmpty != nil {
            note.text = MessageMarkdown.preview(line.note).nilIfEmpty ?? "查看引用"
        } else {
            note.text = line.note.nilIfEmpty
        }
        note.isHidden = note.text == nil
        badge.isHidden = mine || secondary
        portraitId = badge.isHidden ? nil : (line.avatar ?? defaultAvatar)
        if let name = portraitId {
            badge.image = portraits?.image(name) { [weak self] image in
                if self?.portraitId == name { self?.badge.image = image }
            } ?? roleImage(name) ?? ClientProduct.bot.logo
        } else { badge.image = nil }
        leading.constant = badge.isHidden ? 16 : 52
        badge.alpha = line.continued ? 0 : 1
        note.isUserInteractionEnabled = showReference != nil
        note.accessibilityTraits = showReference == nil ? .staticText : .button
        note.accessibilityHint = showReference == nil ? nil : "在对话中定位引用"
        let font = UIFont.preferredFont(forTextStyle: secondary ? .footnote : .body, compatibleWith: traitCollection)
        let key = line.role + (folds && !unfolded ? "\u{1}" : "\u{0}") + line.text
        let reset = messageID != line.id
        messageText = line.text
        if reset || rendered != key || fontSize != font.pointSize {
            let blocks: [MessageMarkdown.Block]
            source = line.markdownSource
            if let source {
                blocks = MessageMarkdown(font: font, mine: mine).blocks(folds && !unfolded ? Self.excerpt(source) : source)
            } else {
                let ink: UIColor = secondary ? .secondaryLabel : .label
                blocks = [.init(kind: .prose, text: NSAttributedString(string: line.text, attributes: [.font: font, .foregroundColor: ink]))]
            }
            body.apply(blocks, mine: mine, selectable: true, delegate: self, reset: reset)
            rendered = key
            messageID = line.id
            fontSize = font.pointSize
            updateMenu()
        }
        let width = max(body.preferredWidth, label.isHidden ? 0 : label.intrinsicContentSize.width,
                        note.isHidden ? 0 : note.intrinsicContentSize.width)
        idealWidth = min(620, max(44, ceil(width) + 30))
        measure(contentView.bounds.width)
    }

    private func measure(_ available: CGFloat) {
        let width = min(idealWidth, floor(0.78 * max(100, available)))
        fit.constant = width
        textHeight.constant = max(20, body.height(for: width - 28))
    }
    override func systemLayoutSizeFitting(_ targetSize: CGSize, withHorizontalFittingPriority horizontal: UILayoutPriority,
                                          verticalFittingPriority vertical: UILayoutPriority) -> CGSize {
        measure(targetSize.width)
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
    private var heights: [String: CGFloat] = [:]
    /// 思考和工具收起时只占一行小字。
    var compactSteps: Bool { false }
    private var toolDetails: [String: Record] = [:]
    private var loadingDetails = Set<String>()
    private var retryDetails = Set<String>()
    private var unfolded = Set<String>()
    private var renderCost: Duration = .zero
    private var displayedContext = ""
    private let latest = UIButton(configuration: .glass())
    private let panel = UIStackView()
    /// 导航栏与输入区之间没有遮挡的区域。消息列表铺满整页，从两端的玻璃下滑过。
    let clearArea = UILayoutGuide()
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
    /// 最近一次失败搜索的调用标识与切换提示的状态。
    private var searchCall = ""
    private var searchState = ""
    private var searchHint = ""
    private var searchTask: Task<Void, Never>?
    private var fieldHeight: NSLayoutConstraint!
    private var fieldWidth: CGFloat = 0
    private var backgroundTask: UIBackgroundTaskIdentifier = .invalid
    private var panelBottom: NSLayoutConstraint!

    init(_ api: API) {
        self.api = api
        super.init(nibName: nil, bundle: nil)
    }
    required init?(coder: NSCoder) { nil }
    deinit { liveTask?.cancel(); rendering?.cancel(); searchTask?.cancel() }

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
        table.register(MessageCardCell.self, forCellReuseIdentifier: "card")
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
        composer.insetsLayoutMarginsFromSafeArea = false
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
        for item in [status, surface.transcript, surface] { panel.addArrangedSubview(item) }
        panel.axis = .vertical
        panel.spacing = 6
        for sub in [table, panel] { sub.translatesAutoresizingMaskIntoConstraints = false; view.addSubview(sub) }
        latest.configuration?.image = UIImage(systemName: "arrow.down")
        latest.configuration?.contentInsets = .zero
        latest.configuration?.preferredSymbolConfigurationForImage = .init(pointSize: 17, weight: .semibold)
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
        view.addLayoutGuide(clearArea)
        // 顶部与底部一样渐变模糊，不用默认的整条硬边。
        table.topEdgeEffect.style = .soft
        table.bottomEdgeEffect.style = .soft
        let edge = UIScrollEdgeElementContainerInteraction()
        edge.scrollView = table
        edge.edge = .bottom
        panel.addInteraction(edge)
        view.addSubview(modelMenu)
        modelMenu.align(above: modelButton)
        // 键盘收起时参考线落在屏幕底边，不挡住输入区下移。
        view.keyboardLayoutGuide.usesBottomSafeArea = false
        let bottom = panel.bottomAnchor.constraint(equalTo: safe.bottomAnchor, constant: -6)
        bottom.priority = .defaultHigh
        panelBottom = bottom
        NSLayoutConstraint.activate([
            latest.widthAnchor.constraint(equalToConstant: 44), latest.heightAnchor.constraint(equalToConstant: 44),
            latest.trailingAnchor.constraint(equalTo: clearArea.trailingAnchor, constant: -14),
            latest.bottomAnchor.constraint(equalTo: clearArea.bottomAnchor, constant: -10),
            table.topAnchor.constraint(equalTo: view.topAnchor), table.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            table.leadingAnchor.constraint(equalTo: view.leadingAnchor), table.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            clearArea.topAnchor.constraint(equalTo: safe.topAnchor), clearArea.bottomAnchor.constraint(equalTo: panel.topAnchor, constant: -6),
            clearArea.leadingAnchor.constraint(equalTo: safe.leadingAnchor), clearArea.trailingAnchor.constraint(equalTo: safe.trailingAnchor),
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
        // 底栏会下沉到底部安全区内，输入区跟着下移，与它相距 10 点。没有底栏的页面停在安全区上方。
        let home = view.window?.safeAreaInsets.bottom ?? 0
        let docked = view.safeAreaInsets.bottom >= home + ModuleDock.height - 1
        let offset: CGFloat = docked ? ModuleDock.sink(home) - 10 : -6
        if panelBottom.constant != offset { panelBottom.constant = offset }
        let spacing: CGFloat = tools.bounds.width < 316 ? 4 : 6
        if tools.spacing != spacing { tools.spacing = spacing }
        if field.bounds.width != fieldWidth { sizeDraft() }
        insetTable()
        updateLatest()
    }

    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        guard scrollView === table else { return }
        updateLatest()
        if table.isDragging || table.isDecelerating, table.contentOffset.y + table.adjustedContentInset.top < 240 { loadEarlier() }
    }

    /// 快滚到开头时调用，由有更早记录的会话取上一页。
    func loadEarlier() {}

    /// 开头插入更早的消息后，正在看的内容留在原处。
    func renderAbove() {
        let anchors = (table.indexPathsForVisibleRows ?? []).filter { displayed.indices.contains($0.row) }.map {
            (id: displayed[$0.row].id, gap: table.rectForRow(at: $0).minY - table.contentOffset.y)
        }
        // 先停住惯性，否则它会按插入前的位置继续滚。
        table.setContentOffset(table.contentOffset, animated: false)
        render()
        for anchor in anchors {
            guard let row = displayed.firstIndex(where: { $0.id == anchor.id }) else { continue }
            let path = IndexPath(row: row, section: 0)
            UIView.performWithoutAnimation {
                table.scrollToRow(at: path, at: .top, animated: false)
                table.layoutIfNeeded()
                // 上方的行排版后高度会变，再对一次位置。
                for _ in 0..<2 {
                    table.contentOffset.y = max(-table.adjustedContentInset.top, table.rectForRow(at: path).minY - anchor.gap)
                    table.layoutIfNeeded()
                }
            }
            break
        }
        updateLatest()
    }

    /// 输入区、键盘和底栏盖住的高度留作列表的底部内边距。原本停在末尾时继续停在末尾。
    private func insetTable() {
        let inset = max(0, view.bounds.maxY - clearArea.layoutFrame.maxY - view.safeAreaInsets.bottom)
        guard abs(table.contentInset.bottom - inset) > 0.5 else { return }
        let follow = distanceToEnd <= 70 && !table.isDragging && !table.isDecelerating
        table.contentInset.bottom = inset
        table.verticalScrollIndicatorInsets.bottom = inset
        if follow && !displayed.isEmpty {
            let end = table.contentSize.height + table.adjustedContentInset.bottom - table.bounds.height
            table.contentOffset.y = max(-table.adjustedContentInset.top, end)
        }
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

    /// 不能发消息的会话在底部放别的操作。
    func showFooter(_ view: UIView) { panel.addArrangedSubview(view) }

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
    var canOpenModelMenu: Bool { canWrite && !busy }
    func updateActions() {
        guard isViewLoaded else { return }
        closeExpiredQuestion()
        stop.isHidden = !busy
        stop.isEnabled = canWrite
        send.isHidden = busy && !allowAppend
        send.isEnabled = hasInput && canWrite && !changingModel && (!busy || allowAppend)
        field.isEditable = canWrite && !surface.listening
        modelButton.isEnabled = canOpenModelMenu && !changingModel
        placeholder.isHidden = !field.text.isEmpty
        surface.light.set(active: busy || field.isFirstResponder || surface.listening, listening: surface.listening)
    }

    /// 正文或光标变化（文件引用候选）。
    var draftMoved: (() -> Void)?
    func textViewDidChange(_ textView: UITextView) {
        sizeDraft()
        updateActions()
        draftMoved?()
    }
    func textViewDidChangeSelection(_ textView: UITextView) { draftMoved?() }
    func textViewDidBeginEditing(_ textView: UITextView) { updateActions(); draftMoved?() }
    func textViewDidEndEditing(_ textView: UITextView) { updateActions(); draftMoved?() }
    override var keyCommands: [UIKeyCommand]? {
        [UIKeyCommand(input: "\r", modifierFlags: .command, action: #selector(keySend))]
    }
    @objc private func keySend() { if send.isEnabled { submit() } }
    func submit() {}
    func stopTurn() {}
    func answer(_ q: Record, _ input: Record) async throws {}
    /// 内核交出的计划：按它执行，或继续规划。
    func decidePlan(_ card: Record, approve: Bool) {}
    func openFile(_ file: Record) {}
    /// 不能在对话里作答的卡片点开后去哪里处理。
    func restrictedAction(_ card: Record) -> (() -> Void)? { nil }
    /// 接力会话的工具与思考只下发摘要，点开时按编号读取全文。
    func toolDetail(_ id: String) async throws -> Record { ["result": "无法读取"] }

    /// 展开的步骤补上已读取的全文；还没读过的开始读取，完成后刷新所在行。状态变化后重新读取。
    private func detailed(_ line: Line) -> Line {
        guard line.calls.contains(where: { $0.flag("detail") }) else { return line }
        var line = line
        if !line.steps.isEmpty {
            line.steps = line.steps.map { expandedTools.contains($0.id) ? detailed($0) : $0 }
            return line
        }
        guard expandedTools.contains(line.id) else { return line }
        let row = line.id
        line.calls = line.calls.map { call in
            guard !call.flag("loaded") else { return call }
            let id = call.text("id"), key = id + ":" + call.text("status")
            if let full = toolDetails[key] { return call.filter { $0.key != "args" }.merging(full) { _, new in new } }
            guard loadingDetails.insert(key).inserted else { return call }
            Task { [weak self] in
                var full: Record, failed = false
                do { full = try await self?.toolDetail(id) ?? [:] }
                catch { full = ["result": error.localizedDescription]; failed = true }
                full["loaded"] = true
                guard let self else { return }
                loadingDetails.remove(key)
                toolDetails[key] = full
                // 没读到的不长期保留，收起再展开时重取。
                if failed { retryDetails.insert(key) }
                guard let index = displayed.firstIndex(where: { $0.id == row || $0.steps.contains { $0.id == row } }) else { return }
                UIView.performWithoutAnimation {
                    self.table.reconfigureRows(at: [IndexPath(row: index, section: 0)])
                    self.table.layoutIfNeeded()
                }
                updateLatest()
            }
            return call
        }
        return line
    }
    private func forgetFailed() {
        retryDetails.forEach { toolDetails[$0] = nil }
        retryDetails.removeAll()
    }
    /// `message` 是引用这个文件的消息全文，用来判断文件在哪一端。
    func fileData(_ path: String, message: String) async -> Data? { nil }
    func modelName(_ id: String) -> String { ModelCatalog.name(id, in: catalog) }

    func selectModel(_ id: String) async throws {
        modelId = id
        showModel(id)
    }
    var conversationContext: String { "" }
    func pickModel() {
        guard modelButton.isEnabled, !modelButton.isHidden else { return }
        TouchFeedback.play(.tap)
        modelMenu.menu = UIMenu(children: [ModelMenu.deferred { [weak self] in
            guard let self, canOpenModelMenu else { return [] }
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
        defer {
            // 刚更新的行还没排版时内容高度不准，先排版再判断离末尾多远。
            if table.window != nil { table.layoutIfNeeded() }
            updateLatest()
        }
        let sameContext = displayedContext == conversationContext
        if !sameContext {
            displayedContext = conversationContext
            expandedTools.removeAll()
            unfolded.removeAll()
            heights.removeAll()
        }
        let nearEnd = distanceToEnd <= 70
        let follow = toBottom || (nearEnd && !table.isDragging && !table.isDecelerating)
        let previous = displayed
        let sameAvatar = displayedAvatar == avatar
        displayedAvatar = avatar
        // 只插入和删除中间变动的行，其余行保留原来的单元格与阅读位置。
        func same(_ a: Line, _ b: Line) -> Bool { a.id == b.id && a.isCard == b.isCard }
        var next = withSearchOffer(Line.grouped(lines))
        if compactSteps {
            var spoken = false
            for i in next.indices {
                if next[i].role == "user" { spoken = false }
                else if !next[i].isCard { next[i].continued = spoken; spoken = true }
            }
        }
        if !expandedTools.isEmpty {
            expandedTools.formIntersection(next.flatMap { [$0] + $0.steps }.filter { !$0.calls.isEmpty }.map(\.id))
        }
        let shorter = min(previous.count, next.count)
        let head = (0..<shorter).first { !same(previous[$0], next[$0]) } ?? shorter
        let tail = (0..<(shorter - head)).first { !same(previous[previous.count - 1 - $0], next[next.count - 1 - $0]) } ?? (shorter - head)
        if sameContext && sameAvatar && table.window != nil && head + tail > 0 && table.numberOfRows(inSection: 0) == previous.count {
            if previous.count != next.count || head < next.count {
                let removed = (head..<(previous.count - tail)).map { IndexPath(row: $0, section: 0) }
                let added = (head..<(next.count - tail)).map { IndexPath(row: $0, section: 0) }
                UIView.performWithoutAnimation {
                    table.performBatchUpdates {
                        displayed = next
                        table.deleteRows(at: removed, with: .none)
                        table.insertRows(at: added, with: .none)
                    }
                }
            } else { displayed = next }
            let changed = displayed.indices.compactMap { i -> IndexPath? in
                if i >= head && i < next.count - tail { return nil }
                let a = previous[i < head ? i : i - next.count + previous.count], b = displayed[i]
                if a.id == b.id && a.text == b.text && a.role == b.role && a.note == b.note && a.continued == b.continued &&
                    a.calls.count == b.calls.count && (!expandedTools.contains(b.id) || (a.calls as NSArray).isEqual(to: b.calls)) &&
                    a.name == b.name && a.avatar == b.avatar && a.reference == b.reference && a.removal == b.removal &&
                    a.notice == b.notice && a.plan == b.plan &&
                    (a.question as NSDictionary?) == (b.question as NSDictionary?) &&
                    a.question.flatMap(questionRestriction) == b.question.flatMap(questionRestriction) {
                    return nil
                }
                return IndexPath(row: i, section: 0)
            }
            if !changed.isEmpty { UIView.performWithoutAnimation { table.reconfigureRows(at: changed) } }
        } else {
            displayed = next
            table.reloadData()
        }
        if follow && !displayed.isEmpty {
            table.layoutIfNeeded()
            table.scrollToRow(at: IndexPath(row: displayed.count - 1, section: 0), at: .bottom, animated: false)
        }
    }

    /// 只看最近一次联网搜索：失败且可改用 Coda 搜索时，在那一轮末尾显示切换卡。
    private func withSearchOffer(_ rows: [Line]) -> [Line] {
        guard let last = lines.last(where: { $0.role == "tool" && $0.name == "web_search" && $0.note != "running" }),
              last.note == "error", let call = last.calls.last,
              (call["result"] as? String)?.contains(CodaSearch.offer) == true,
              let row = rows.firstIndex(where: { row in row.id == last.id || row.steps.contains { $0.id == last.id } }) else { return rows }
        let id = call.text("id", last.id)
        if searchCall != id {
            searchCall = id
            searchState = ""
            // 搜索设置各设备独立，连接电脑时手机改不了电脑的设置。
            if api.device == nil { checkSearchOffer() } else {
                searchState = "computer"
                searchHint = "可在电脑的联网搜索设置里改用 Coda 搜索。"
            }
        }
        guard !searchState.isEmpty else { return rows }
        var card = Line(searchState == "switched" ? "已改用 Coda 搜索" : "联网搜索失败", role: "codaSearch", id: "codaSearch:" + id, note: searchState)
        card.name = searchHint
        var result = rows
        result.insert(card, at: rows[row...].firstIndex { $0.role == "user" } ?? rows.count)
        return result
    }

    /// 已在用 Coda 搜索或当前账号用不了时不提示。
    func checkSearchOffer() {
        guard api.device == nil, !searchCall.isEmpty, !["switched", "switching"].contains(searchState) else { return }
        searchTask?.cancel()
        let id = searchCall
        searchTask = Task { [weak self] in
            guard let found = try? await CodaSearch.load(), !Task.isCancelled, let self, searchCall == id else { return }
            let shown = found.provider != "coda" && found.state != "notConfigured"
            searchState = shown ? found.state : ""
            searchHint = found.hint
            render()
        }
    }

    private func acceptSearchOffer() {
        switch searchState {
        case "signedOut": (view.window?.rootViewController as? RootTabs)?.signIn(from: self)
        case "unknown": checkSearchOffer()
        case "available":
            searchTask?.cancel()
            searchState = "switching"
            render()
            performTask { [weak self] in
                do { try await CodaSearch.select() } catch {
                    self?.searchState = "available"
                    self?.render()
                    throw error
                }
                guard let self else { return }
                searchState = "switched"
                searchHint = "重新提问即可继续。"
                TouchFeedback.play(.success, from: self)
                render()
            }
        default: break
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
        case "retract":
            // 内核作废了这一段，后面会给出新的内容。
            lines.removeAll { $0.id == id }
        case "compaction":
            if event.flag("active") { setStatus("正在整理较早的对话…", .thinking) } else { setStatus("正在思考…", .thinking) }
            return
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
        // 排版跟不上时自动放慢刷新，给触摸和滚动留出时间。
        let pause = min(.milliseconds(400), max(.milliseconds(65), renderCost * 3))
        rendering = Task { [weak self] in
            try? await Task.sleep(for: pause)
            guard !Task.isCancelled, let self else { return }
            rendering = nil
            renderCost = ContinuousClock().measure { self.render() }
        }
    }

    func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int { displayed.count }
    // 显示过的行按实际高度估算：统一估高在长回复多时误差很大，开头插入内容后会跳位、叠行。
    func tableView(_ tableView: UITableView, estimatedHeightForRowAt indexPath: IndexPath) -> CGFloat {
        guard displayed.indices.contains(indexPath.row) else { return 76 }
        let line = displayed[indexPath.row]
        return heights[line.id] ?? (line.isCard ? 48 : 76)
    }
    func tableView(_ tableView: UITableView, willDisplay cell: UITableViewCell, forRowAt indexPath: IndexPath) {
        guard displayed.indices.contains(indexPath.row), cell.frame.height > 1 else { return }
        heights[displayed[indexPath.row].id] = cell.frame.height
    }
    func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        guard displayed.indices.contains(indexPath.row) else { return UITableViewCell() }
        let line = displayed[indexPath.row]
        if line.isCard, let cell = tableView.dequeueReusableCell(withIdentifier: "card", for: indexPath) as? MessageCardCell {
            let restriction = line.question.flatMap(questionRestriction)
            cell.revise = line.question.flatMap { card in
                card.flag("plan") ? { [weak self] in self?.decidePlan(card, approve: false) } : nil
            }
            cell.respond = line.question.flatMap { card in
                if card.flag("answered") { return nil }
                if card.flag("plan") { return { [weak self] in self?.decidePlan(card, approve: true) } }
                return restriction == nil ? { [weak self] in self?.openQuestion(card) } : restrictedAction(card)
            }
            if line.role == "codaSearch", !["switched", "computer"].contains(line.note) {
                cell.respond = { [weak self] in self?.acceptSearchOffer() }
            }
            cell.toggleStep = { [weak self, weak cell] id in
                guard let self, let cell, let path = table.indexPath(for: cell) else { return }
                forgetFailed()
                if expandedTools.remove(id) == nil { expandedTools.insert(id) }
                UIView.performWithoutAnimation {
                    self.table.reconfigureRows(at: [path])
                    self.table.layoutIfNeeded()
                }
                updateLatest()
            }
            cell.compact = compactSteps
            cell.apply(detailed(line), restriction: restriction, expanded: expandedTools)
            cell.removeMessage = removalAction(for: line)
            cell.menu = { [weak self] in self?.rowMenu(line) }
            cell.toggle = { [weak self, weak cell] in
                guard let self, let cell, let path = table.indexPath(for: cell) else { return }
                let id = displayed[path.row].id
                forgetFailed()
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
        cell.apply(line, defaultAvatar: displayedAvatar, portraits: portraits,
                   unfolded: unfolded.contains(line.id))
        cell.toggleFold = { [weak self, weak cell] in
            guard let self, let cell, let path = table.indexPath(for: cell), displayed.indices.contains(path.row) else { return }
            let id = displayed[path.row].id
            let folding = unfolded.remove(id) != nil
            if !folding { unfolded.insert(id) }
            UIView.performWithoutAnimation {
                self.table.reconfigureRows(at: [path])
                self.table.layoutIfNeeded()
                if folding { self.table.scrollToRow(at: path, at: .none, animated: false) }
            }
            updateLatest()
        }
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
            if Bubble.folds(displayed[row]), unfolded.insert(id).inserted { table.reconfigureRows(at: [target]) }
            table.scrollToRow(at: target, at: .middle, animated: false)
            table.layoutIfNeeded()
            table.selectRow(at: target, animated: false, scrollPosition: .none)
            table.deselectRow(at: target, animated: !UIAccessibility.isReduceMotionEnabled)
            UIAccessibility.post(notification: .layoutChanged, argument: table.cellForRow(at: target))
        }
        sheet(page)
    }

    func removalAction(for line: Line) -> (() -> Void)? { nil }
    /// 长按消息的附加操作（改写、回退、分叉、子代理等）。
    func messageActions(for line: Line) -> [UIMenuElement] { [] }

    func refreshMessageActions() {
        for index in table.indexPathsForVisibleRows ?? [] where displayed.indices.contains(index.row) {
            let remove = removalAction(for: displayed[index.row])
            let cell = table.cellForRow(at: index)
            (cell as? Bubble)?.removeMessage = remove
            (cell as? MessageCardCell)?.removeMessage = remove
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
        displayed.indices.contains(indexPath.row) ? rowMenu(displayed[indexPath.row]) : nil
    }

    private func rowMenu(_ line: Line) -> UIContextMenuConfiguration? {
        var extra = Bubble.actions(source: line.markdownSource, remove: removalAction(for: line))
        if line.role == "error" {
            extra.insert(touchAction(.success, title: "复制", image: icon("doc.on.doc")) { _ in UIPasteboard.general.string = line.text }, at: 0)
        }
        extra += messageActions(for: line)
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
        // 计划由卡片上的两个按钮决定，点卡片其他地方不作答。
        guard questionRestriction(q) == nil, !q.flag("plan"), presentedViewController == nil else { return }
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
        let form = permission ? [] : q.rows("fields")
        if !form.isEmpty {
            sheet(ElicitPage(title, message: message, fields: ElicitField.ask(form)) { answer in
                reply(answer.text("action") == "accept" ? ["values": answer.object("content")] : ["skipped": true])
            })
            return
        }
        if !permission, q.flag("modelChoice"), let models = q["options"] as? [String], !models.isEmpty {
            sheet(MediaChoicePage(q, models: models, reply: reply))
            return
        }
        let alert = UIAlertController(title: title, message: message, preferredStyle: .alert)
        let names = (q["options"] as? [String]) ?? (permission ? [] : q.rows("botChoice").map { $0.text("label", $0.text("name")) })
        var seen = Set<String>()
        let options = names.filter { !$0.isEmpty && seen.insert($0).inserted }
        if !permission && q.flag("multiple") && !options.isEmpty {
            var field: Record = ["field": "answer", "title": message.isEmpty ? title : message, "type": "checkbox", "options": options]
            field["defaultValue"] = q["defaultValue"]
            sheet(ElicitPage(title, message: "", fields: ElicitField.ask([field])) { answer in
                let picked = answer.object("content")["answer"] as? [String] ?? []
                reply(picked.isEmpty ? ["skipped": true] : ["answer": picked.joined(separator: "、")])
            })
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
