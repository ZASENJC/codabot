import CoreLocation
import MapKit
import UIKit

/// 回合中由这台手机代为执行的只读查询：当前位置、附近地点、路线和天气。
/// 电脑会话经签名接力回传，本机会话直接交回进程内宿主。
@MainActor
enum PhoneQuery {
    private static let settingKey = "phoneLocationEnabled"
    static var enabled: Bool {
        get { UserDefaults.standard.object(forKey: settingKey) as? Bool ?? true }
        set { UserDefaults.standard.set(newValue, forKey: settingKey) }
    }

    /// 查询当前位置天气时，把所在城市计入匿名人次。
    private static let statsKey = "phoneRegionStats"
    static var countsRegion: Bool {
        get { UserDefaults.standard.object(forKey: statsKey) as? Bool ?? true }
        set { UserDefaults.standard.set(newValue, forKey: statsKey) }
    }

    static func answer(_ call: Record, api: API, signed: Bool) {
        let id = call.text("callId")
        guard !id.isEmpty else { return }
        Task {
            var body: Record = ["callId": id]
            do {
                guard UIApplication.shared.applicationState != .background else { throw ServiceError("手机不在前台，无法读取") }
                body["deviceResult"] = try await run(call.text("name"), call.object("args"))
            } catch {
                body["deviceError"] = (error as? ServiceError)?.localizedDescription ?? "手机查询失败，请稍后再试"
            }
            let endpoint: Endpoint = signed ? .botRelayAnswer : .agentAnswer
            // 回传丢失会让这一轮一直等到超时，断线恢复后补一次。
            for attempt in 0..<2 {
                do { _ = try await api.json(endpoint, body); return }
                catch let error as ServiceError where error.status == 404 { return }
                catch { if attempt == 0 { try? await Task.sleep(for: .seconds(1)) } }
            }
        }
    }

    private static func run(_ name: String, _ args: Record) async throws -> Record {
        switch name {
        case "currentLocation": try await location(precise: args.text("precision") == "precise")
        case "nearbyPlaces": try await places(args)
        case "planRoute": try await route(args)
        case "localWeather": try await weather(args.text("place"))
        default: throw ServiceError("请更新手机上的 Coda Bot")
        }
    }

    // MARK: 位置

    private struct Spot {
        var point: CLLocationCoordinate2D
        var country = "", code = "", province = "", city = "", district = "", street = ""
        var label: Record {
            ["country": country, "province": province, "city": city, "district": district].filter { !(($0.value as? String) ?? "").isEmpty }
        }

        init(_ point: CLLocationCoordinate2D, _ mark: CLPlacemark?) {
            self.point = point
            country = mark?.country ?? ""
            code = mark?.isoCountryCode ?? ""
            province = mark?.administrativeArea ?? ""
            city = mark?.locality ?? mark?.subAdministrativeArea ?? ""
            district = mark?.subLocality ?? ""
            street = mark?.thoroughfare ?? ""
        }
    }

    private static let locale = Locale(identifier: "zh_CN")

    /// 当前位置。大陆境内的坐标换算为地图使用的 GCJ-02。
    private static func here() async throws -> (Spot, CLLocation) {
        guard enabled else { throw ServiceError("用户已在 Coda 设置中关闭「使用位置」，请改问所在城市") }
        let fix = try await Locator.shared.current()
        let mark = try? await CLGeocoder().reverseGeocodeLocation(fix, preferredLocale: locale).first
        var spot = Spot(fix.coordinate, mark)
        if spot.code == "CN" { spot.point = ChinaOffset.convert(fix.coordinate) }
        return (spot, fix)
    }

    private static func location(precise: Bool) async throws -> Record {
        let (spot, fix) = try await here()
        var result = spot.label
        guard precise else {
            guard !result.isEmpty else { throw ServiceError("暂时无法识别所在城市") }
            return result
        }
        if !spot.street.isEmpty { result["street"] = spot.street }
        result["location"] = String(format: "%.5f,%.5f", spot.point.longitude, spot.point.latitude)
        result["coordinateSystem"] = spot.code == "CN" ? "gcj02" : "wgs84"
        result["accuracyMetres"] = Int(fix.horizontalAccuracy.rounded())
        if spot.code.isEmpty { result["note"] = "未能识别地区，坐标未换算，在中国大陆用于高德会偏几百米" }
        if Locator.shared.approximate { result["note"] = "用户只允许大致位置，误差可达数公里" }
        return result
    }

    // MARK: 附近地点

    private static func places(_ args: Record) async throws -> Record {
        let keyword = args.text("keyword").trimmed, near = args.text("near").trimmed
        guard !keyword.isEmpty else { throw ServiceError("缺少要找的地点") }
        let radius = min(50_000, max(200, args["radius"] == nil ? 3_000 : Double(args.number("radius"))))
        var center: CLLocationCoordinate2D
        var result: Record = [:]
        if near.isEmpty {
            let (spot, _) = try await here()
            center = spot.point
            result = spot.label
        } else {
            let request = MKLocalSearch.Request()
            request.naturalLanguageQuery = near
            guard let item = try await search(request).first(where: { inCountry($0, args.text("country")) }) else { throw ServiceError("系统地图没有找到「\(near)」") }
            center = item.location.coordinate
            result["near"] = item.name ?? near
        }
        let request = MKLocalSearch.Request()
        request.naturalLanguageQuery = keyword
        request.region = MKCoordinateRegion(center: center, latitudinalMeters: radius * 2, longitudinalMeters: radius * 2)
        request.regionPriority = .required
        let origin = CLLocation(latitude: center.latitude, longitude: center.longitude)
        let found = try await search(request).map { ($0, $0.location.distance(from: origin)) }
            .filter { $0.1 <= radius * 1.1 }.sorted { $0.1 < $1.1 }.prefix(8)
        result["pois"] = found.map { item, distance in
            let point = item.location.coordinate
            var row: Record = [
                "name": item.name ?? keyword, "address": (item.address?.fullAddress ?? "").replacingOccurrences(of: "^中国", with: "", options: .regularExpression), "distance": Int(distance.rounded()),
                "location": ["longitude": (point.longitude * 1e5).rounded() / 1e5, "latitude": (point.latitude * 1e5).rounded() / 1e5]
            ]
            if let phone = item.phoneNumber { row["tel"] = phone }
            if let kind = item.pointOfInterestCategory?.rawValue { row["type"] = kind.replacingOccurrences(of: "MKPOICategory", with: "") }
            return row
        }
        result["source"] = "系统地图"
        if found.isEmpty { result["note"] = "\(Int(radius)) 米内没有找到，可扩大范围或换关键词" }
        return result
    }

    /// 国内的系统地图查不到境外地点时，会拿国内同名的店铺充数。
    private static func inCountry(_ item: MKMapItem, _ country: String) -> Bool {
        guard let found = item.placemark.isoCountryCode?.uppercased(), !country.isEmpty else { return true }
        let china = ["CN", "HK", "MO", "TW"], asked = country.uppercased()
        return found == asked || china.contains(found) && china.contains(asked)
    }

    private static func search(_ request: MKLocalSearch.Request) async throws -> [MKMapItem] {
        do { return try await MKLocalSearch(request: request).start().mapItems }
        catch let error as MKError where error.code == .placemarkNotFound { return [] }
        catch { throw ServiceError("系统地图暂时不可用，请稍后再试") }
    }

    // MARK: 路线

    private struct Stop {
        var name: String, address = "", point: CLLocationCoordinate2D, current = false
        var item: MKMapItem { MKMapItem(location: CLLocation(latitude: point.latitude, longitude: point.longitude), address: nil) }
        var record: Record {
            var row: Record = ["name": name, "location": ["longitude": (point.longitude * 1e5).rounded() / 1e5, "latitude": (point.latitude * 1e5).rounded() / 1e5]]
            if !address.isEmpty { row["address"] = address }
            if current { row["current"] = true }
            return row
        }
    }

    private static func stop(_ name: String, _ location: String, near: CLLocationCoordinate2D?, country: String) async throws -> Stop {
        let pair = location.split(whereSeparator: { ",， ".contains($0) }).compactMap { Double($0) }
        if pair.count == 2, abs(pair[0]) <= 180, abs(pair[1]) <= 90 {
            return Stop(name: name.nilIfEmpty ?? "起点", point: CLLocationCoordinate2D(latitude: pair[1], longitude: pair[0]))
        }
        guard !name.isEmpty else { throw ServiceError("起点坐标无效，应为「经度,纬度」") }
        let request = MKLocalSearch.Request()
        request.naturalLanguageQuery = name
        if let near { request.region = MKCoordinateRegion(center: near, latitudinalMeters: 100_000, longitudinalMeters: 100_000) }
        guard let item = try await search(request).first(where: { inCountry($0, country) }) else { throw ServiceError("系统地图没有找到「\(name)」。国内请写明城市，境外地点可能查不到") }
        return Stop(name: item.name ?? name, address: item.address?.fullAddress ?? "", point: item.location.coordinate)
    }

    private static func route(_ args: Record) async throws -> Record {
        let to = args.text("to").trimmed, from = args.text("from").trimmed
        guard !to.isEmpty else { throw ServiceError("缺少目的地") }
        let origin: Stop
        if from.isEmpty, args.text("fromLocation").isEmpty {
            origin = Stop(name: "当前位置", point: try await here().0.point, current: true)
        } else {
            origin = try await stop(from, args.text("fromLocation"), near: nil, country: args.text("fromCountry", args.text("country")))
        }
        let target = try await stop(to, args.text("toLocation"), near: origin.point, country: args.text("country"))
        let straight = CLLocation(latitude: origin.point.latitude, longitude: origin.point.longitude)
            .distance(from: CLLocation(latitude: target.point.latitude, longitude: target.point.longitude))
        let asked = args["modes"] as? [String] ?? []
        let modes = asked.isEmpty ? (straight < 1_500 ? ["walking"] : ["driving", "transit"]) : asked
        var routes: [Record] = [], failed: [String] = []
        for mode in modes.prefix(4) {
            if let row = await path(mode, origin, target) { routes.append(row) } else { failed.append(mode) }
        }
        guard !routes.isEmpty else { throw ServiceError("系统地图没有给出从「\(origin.name)」到「\(target.name)」的路线") }
        var result: Record = ["origin": origin.record, "destination": target.record, "routes": routes, "source": "系统地图"]
        if !failed.isEmpty { result["unavailable"] = failed }
        return result
    }

    private static func path(_ mode: String, _ origin: Stop, _ target: Stop) async -> Record? {
        let request = MKDirections.Request()
        request.source = origin.item
        request.destination = target.item
        switch mode {
        case "driving": request.transportType = .automobile
        case "walking": request.transportType = .walking
        case "cycling": request.transportType = .cycling
        // 系统只提供公共交通的用时，不提供线路。
        case "transit":
            request.transportType = .transit
            guard let eta = try? await MKDirections(request: request).calculateETA() else { return nil }
            var row: Record = ["mode": mode, "duration": Int(eta.expectedTravelTime.rounded()), "note": "没有线路和换乘信息"]
            if eta.distance > 0 { row["distance"] = Int(eta.distance.rounded()) }
            return row
        default: return nil
        }
        guard let best = try? await MKDirections(request: request).calculate().routes.first else { return nil }
        var row: Record = ["mode": mode, "distance": Int(best.distance.rounded()), "duration": Int(best.expectedTravelTime.rounded())]
        if !best.name.isEmpty { row["via"] = best.name }
        let steps = best.steps.filter { !$0.instructions.isEmpty }
        row["steps"] = steps.prefix(12).map { "\($0.instructions)（\(Int($0.distance.rounded())) 米）" }
        if steps.count > 12 { row["moreSteps"] = steps.count - 12 }
        return row
    }

    // MARK: 天气

    private static func weather(_ place: String) async throws -> Record {
        let name = place.trimmed
        let current = name.isEmpty ? try await here().0 : nil
        var result: Record
        if let found = await WeatherSource.cloud(current?.point, place: name) { result = found } else {
            var spot = current
            if spot == nil { spot = await find(name) }
            guard let spot else { throw ServiceError("没有找到「\(name)」。国内请写省市区，海外请用英文城市名") }
            result = try await WeatherSource.meteo(spot.point)
            result.merge(spot.label) { _, new in new }
        }
        let zone = TimeZone(identifier: result.text("timezone")) ?? .current
        result["forecasts"] = labelled(result.rows("forecasts"), zone: zone)
        if result.text("city").isEmpty { result["city"] = name.nilIfEmpty ?? "当前位置" }
        return result
    }

    /// 系统地图在国内查不到海外城市时会拿同名地点充数，省市名对不上就改查全球地名库。
    private static func find(_ place: String) async -> Spot? {
        if let mark = try? await CLGeocoder().geocodeAddressString(place, in: nil, preferredLocale: locale).first, let point = mark.location?.coordinate {
            let names = [mark.administrativeArea, mark.locality, mark.subAdministrativeArea, mark.subLocality].compactMap { $0 }
                .map { $0.replacingOccurrences(of: "(特别行政区|自治区|省|市|区|县|州)$", with: "", options: .regularExpression) }
            if names.contains(where: { $0.count > 1 && place.localizedCaseInsensitiveContains($0) }) { return Spot(point, mark) }
        }
        guard let city = await WeatherSource.city(place) else { return nil }
        var spot = Spot(CLLocationCoordinate2D(latitude: (city["latitude"] as? NSNumber)?.doubleValue ?? 0, longitude: (city["longitude"] as? NSNumber)?.doubleValue ?? 0), nil)
        spot.code = city.text("country_code"); spot.country = city.text("country")
        spot.province = city.text("admin1"); spot.city = city.text("name")
        return spot
    }

    /// 标明每天是今天、明天还是周几。模型在手机本机会话里不知道当前日期。
    private static func labelled(_ rows: [Record], zone: TimeZone) -> [Record] {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = zone
        let parser = DateFormatter()
        parser.calendar = calendar; parser.timeZone = zone; parser.locale = Locale(identifier: "en_US_POSIX"); parser.dateFormat = "yyyy-MM-dd"
        let today = calendar.startOfDay(for: Date())
        return rows.compactMap { row in
            guard let date = parser.date(from: row.text("date")) else { return row }
            let gap = calendar.dateComponents([.day], from: today, to: calendar.startOfDay(for: date)).day ?? 0
            // 有的来源从前一天开始。
            guard gap >= 0 else { return nil }
            var row = row
            row["day"] = gap == 0 ? "今天" : gap == 1 ? "明天" : "周" + ["日", "一", "二", "三", "四", "五", "六"][calendar.component(.weekday, from: date) - 1]
            return row
        }
    }
}

/// 单次读取当前位置，同时到来的查询共用一次结果。
@MainActor
private final class Locator: NSObject, @preconcurrency CLLocationManagerDelegate {
    static let shared = Locator()
    private let manager = CLLocationManager()
    private var reading: Task<CLLocation, Error>?
    private var allowed: CheckedContinuation<Void, Never>?
    private var waiting: CheckedContinuation<CLLocation, Error>?
    var approximate: Bool { manager.accuracyAuthorization == .reducedAccuracy }

    private override init() {
        super.init()
        manager.delegate = self
        manager.desiredAccuracy = kCLLocationAccuracyHundredMeters
    }

    func current() async throws -> CLLocation {
        if let reading { return try await reading.value }
        let task = Task { try await read() }
        reading = task
        defer { reading = nil }
        return try await task.value
    }

    private func read() async throws -> CLLocation {
        guard await Task.detached(operation: { CLLocationManager.locationServicesEnabled() }).value else {
            throw ServiceError("手机的定位服务已关闭")
        }
        if manager.authorizationStatus == .notDetermined {
            let limit = Task { try await Task.sleep(for: .seconds(55)); allow() }
            await withCheckedContinuation { allowed = $0; manager.requestWhenInUseAuthorization() }
            limit.cancel()
        }
        switch manager.authorizationStatus {
        case .authorizedWhenInUse, .authorizedAlways: break
        case .notDetermined: throw ServiceError("用户还没有选择是否允许使用位置")
        case .restricted: throw ServiceError("这台手机限制了定位")
        default: throw ServiceError("用户没有允许 Coda 使用位置，可在手机的系统设置中打开")
        }
        if let known = manager.location, fresh(known, within: 60), known.horizontalAccuracy <= 200 || approximate { return known }
        let limit = Task {
            try await Task.sleep(for: .seconds(10))
            // 没有等到新结果时，几分钟内的位置仍然可用。
            if let known = manager.location, fresh(known, within: 600) { finish(.success(known)) }
            else { finish(.failure(ServiceError("定位超时，可能在室内或信号较弱"))) }
        }
        defer { limit.cancel() }
        return try await withCheckedThrowingContinuation { waiting = $0; manager.requestLocation() }
    }

    private func fresh(_ location: CLLocation, within seconds: TimeInterval) -> Bool {
        location.horizontalAccuracy >= 0 && -location.timestamp.timeIntervalSinceNow < seconds
    }

    private func allow() { allowed?.resume(); allowed = nil }
    private func finish(_ result: Result<CLLocation, Error>) { waiting?.resume(with: result); waiting = nil }

    func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
        if manager.authorizationStatus != .notDetermined { allow() }
    }
    func locationManager(_ manager: CLLocationManager, didUpdateLocations locations: [CLLocation]) {
        if let last = locations.last, last.horizontalAccuracy >= 0 { finish(.success(last)) }
    }
    func locationManager(_ manager: CLLocationManager, didFailWithError error: Error) {
        // 暂时取不到时系统会继续尝试，由超时收尾。
        if (error as? CLError)?.code == .locationUnknown { return }
        finish(.failure(ServiceError("暂时无法定位")))
    }
}

/// WGS-84 到 GCJ-02 的公开近似换算，误差在几米内。只用于中国大陆境内的坐标。
enum ChinaOffset {
    static func convert(_ point: CLLocationCoordinate2D) -> CLLocationCoordinate2D {
        let x = point.longitude - 105, y = point.latitude - 35
        func wave(_ value: Double, _ a: Double, _ b: Double, _ c: Double) -> Double {
            (a * sin(value * .pi) + b * sin(value / 3 * .pi) + c * sin(value / 12 * .pi)) * 2 / 3
        }
        let ripple = (20 * sin(6 * x * .pi) + 20 * sin(2 * x * .pi)) * 2 / 3
        var latitude = -100 + 2 * x + 3 * y + 0.2 * y * y + 0.1 * x * y + 0.2 * sqrt(abs(x)) + ripple
        latitude += (20 * sin(y * .pi) + 40 * sin(y / 3 * .pi)) * 2 / 3 + (160 * sin(y / 12 * .pi) + 320 * sin(y * .pi / 30)) * 2 / 3
        var longitude = 300 + x + 2 * y + 0.1 * x * x + 0.1 * x * y + 0.1 * sqrt(abs(x)) + ripple
        longitude += wave(x, 20, 40, 150) + 300 * sin(x / 30 * .pi) * 2 / 3
        let radians = point.latitude / 180 * .pi, eccentricity = 0.00669342162296594323, axis = 6_378_245.0
        let magic = 1 - eccentricity * sin(radians) * sin(radians), root = sqrt(magic)
        latitude = latitude * 180 / (axis * (1 - eccentricity) / (magic * root) * .pi)
        longitude = longitude * 180 / (axis / root * cos(radians) * .pi)
        return CLLocationCoordinate2D(latitude: point.latitude + latitude, longitude: point.longitude + longitude)
    }
}

/// 免密钥的公开天气来源，按地区排先后，失败时换下一个。只发送保留两位小数的坐标（约一公里）。
/// 天气先经账号服务查和风，密钥在服务端。未登录、未配置或失败时改用 Open-Meteo。
/// Open-Meteo 的免费服务只限非商业用途，商用前须取得授权。
@MainActor
private enum WeatherSource {
    private static var known: [String: (Date, Record)] = [:]
    /// 账号服务刚失败过，十分钟内直接用备用来源。
    private static var cloudFailed: Date?
    private static let session: URLSession = {
        let setup = URLSessionConfiguration.ephemeral
        setup.timeoutIntervalForRequest = 8
        setup.timeoutIntervalForResource = 12
        setup.httpAdditionalHeaders = ["User-Agent": "CodaBot", "Accept": "application/json"]
        return URLSession(configuration: setup)
    }()

    private static func grid(_ point: CLLocationCoordinate2D) -> (String, String) {
        (String(format: "%.2f", point.latitude), String(format: "%.2f", point.longitude))
    }

    private static func recent(_ key: String) -> Record? {
        known[key].flatMap { -$0.0.timeIntervalSinceNow < 600 ? $0.1 : nil }
    }

    private static func keep(_ key: String, _ value: Record) {
        if known.count > 40 { known.removeAll() }
        known[key] = (Date(), value)
    }

    /// 和风天气。返回空值时由调用方改用备用来源。
    static func cloud(_ point: CLLocationCoordinate2D? = nil, place: String = "") async -> Record? {
        var body: Record = [:], key = "cloud:" + place
        if let point {
            let (latitude, longitude) = grid(point)
            // 统计按天计次，换日或改动开关后不沿用缓存。
            key += "\(latitude),\(longitude),\(PhoneQuery.countsRegion),\(Int((Date().timeIntervalSince1970 + 28_800) / 86_400))"
            body = ["latitude": Double(latitude) ?? 0, "longitude": Double(longitude) ?? 0, "countRegion": PhoneQuery.countsRegion]
        } else {
            guard place.count <= 80 else { return nil }
            body["place"] = place
        }
        if let value = recent(key) { return value }
        if let cloudFailed, -cloudFailed.timeIntervalSinceNow < 600 { return nil }
        let data: Record
        do { data = try await API().json(.desktopWeather, body) }
        catch {
            // 只有限速和服务故障才暂停，地点无效、未登录或取消不算。
            if let status = (error as? ServiceError)?.status, status == 429 || status >= 500 { cloudFailed = Date() }
            return nil
        }
        let days = data.rows("days"), area = data.object("place")
        guard !days.isEmpty else { return nil }
        var result = data.object("now")
        result["forecasts"] = days.map { day in
            var row: Record = ["date": day.text("date")]
            for (from, to) in [("dayWeather", "dayweather"), ("nightWeather", "nightweather"), ("high", "daytemp"), ("low", "nighttemp"),
                               ("rainPercent", "rainPercent"), ("uvIndex", "uvIndex"), ("sunrise", "sunrise"), ("sunset", "sunset")] { row[to] = day[from] }
            return row
        }
        result["hours"] = data.rows("hours")
        result["source"] = data.text("source")
        result["sourceLinks"] = data["attributions"]
        result["updatedAt"] = data["updatedAt"]
        result["link"] = area.text("link").nilIfEmpty
        result["timezone"] = area.text("timezone")
        result["district"] = area.text("name")
        result["city"] = area.text("city").nilIfEmpty ?? area.text("name")
        result["province"] = area.text("province")
        result["country"] = area.text("country")
        keep(key, result)
        return result
    }

    static func meteo(_ point: CLLocationCoordinate2D) async throws -> Record {
        let (latitude, longitude) = grid(point), key = latitude + "," + longitude
        if let value = recent(key) { return value }
        guard var value = try? await meteo(latitude, longitude), !value.rows("forecasts").isEmpty else {
            throw ServiceError("天气服务暂时不可用，请稍后再试")
        }
        value["source"] = "Open-Meteo"
        value["sourceLinks"] = ["https://open-meteo.com/"]
        keep(key, value)
        return value
    }

    /// 按名称查城市，例如「Paris, Texas」。只接受有人口记录的城市，逗号后的州或国家须对得上。
    static func city(_ place: String) async -> Record? {
        let parts = place.split(whereSeparator: { ",，".contains($0) }).map { $0.trimmingCharacters(in: .whitespaces) }
        var address = URLComponents(string: "https://geocoding-api.open-meteo.com/v1/search")
        address?.queryItems = [URLQueryItem(name: "name", value: parts.first ?? place), URLQueryItem(name: "count", value: "20"), URLQueryItem(name: "language", value: "en")]
        guard let url = address?.url?.absoluteString, let rows = try? await get(url).rows("results") else { return nil }
        return rows.first { row in
            let areas = ["country", "country_code", "admin1", "admin2"].map { row.text($0).lowercased() }
            return row.number("population") > 10_000 && parts.dropFirst().allSatisfy { areas.contains($0.lowercased()) }
        }
    }

    private static func get(_ address: String) async throws -> Record {
        guard let url = URL(string: address) else { throw ServiceError("地址无效") }
        let (data, response) = try await session.data(from: url)
        guard (response as? HTTPURLResponse)?.statusCode == 200, data.count < 2_000_000,
              let value = try JSONSerialization.jsonObject(with: data) as? Record else { throw ServiceError("天气服务无响应") }
        return value
    }

    private static func whole(_ value: Any?) -> String? {
        (value as? NSNumber).map(\.doubleValue).flatMap { abs($0) < 200 ? String(Int($0.rounded())) : nil }
    }

    private static func meteo(_ latitude: String, _ longitude: String) async throws -> Record {
        let data = try await get("https://api.open-meteo.com/v1/forecast?latitude=\(latitude)&longitude=\(longitude)"
            + "&current=temperature_2m,apparent_temperature,relative_humidity_2m,weather_code,wind_speed_10m"
            + "&hourly=temperature_2m,weather_code,precipitation_probability&forecast_hours=24"
            + "&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,uv_index_max,sunrise,sunset&timezone=auto&forecast_days=7")
        let now = data.object("current"), daily = data.object("daily"), hourly = data.object("hourly")
        var result: Record = ["weather": sky(now["weather_code"])]
        result["temperature"] = whole(now["temperature_2m"])
        result["feelsLike"] = whole(now["apparent_temperature"])
        result["humidityPercent"] = whole(now["relative_humidity_2m"])
        result["windKmh"] = whole(now["wind_speed_10m"])
        result["timezone"] = data.text("timezone")
        func value(_ name: String, _ index: Int, in table: Record) -> Any? {
            let values = table[name] as? [Any] ?? []
            return values.indices.contains(index) ? values[index] : nil
        }
        func column(_ name: String, _ index: Int) -> Any? { value(name, index, in: daily) }
        result["hours"] = (hourly["time"] as? [String] ?? []).prefix(24).enumerated().map { index, time in
            var row: Record = ["date": String(time.prefix(10)), "time": String(time.suffix(5)), "weather": sky(value("weather_code", index, in: hourly))]
            row["temperature"] = whole(value("temperature_2m", index, in: hourly))
            row["rainPercent"] = whole(value("precipitation_probability", index, in: hourly))
            return row
        }
        result["forecasts"] = (daily["time"] as? [String] ?? []).enumerated().map { index, day in
            var row: Record = ["date": day, "dayweather": sky(column("weather_code", index))]
            row["daytemp"] = whole(column("temperature_2m_max", index))
            row["nighttemp"] = whole(column("temperature_2m_min", index))
            row["rainPercent"] = whole(column("precipitation_probability_max", index))
            row["uvIndex"] = whole(column("uv_index_max", index))
            for name in ["sunrise", "sunset"] { row[name] = (column(name, index) as? String).map { String($0.suffix(5)) } }
            return row
        }
        return result
    }

    /// WMO 天气代码。
    private static func sky(_ code: Any?) -> String {
        guard let code = (code as? NSNumber)?.intValue else { return "" }
        return switch code {
        case 0: "晴"
        case 1: "大部晴朗"
        case 2: "多云"
        case 3: "阴"
        case 45, 48: "雾"
        case 51...55: "毛毛雨"
        case 56, 57, 66, 67: "冻雨"
        case 61: "小雨"
        case 63: "中雨"
        case 65: "大雨"
        case 71: "小雪"
        case 73: "中雪"
        case 75: "大雪"
        case 77: "雪粒"
        case 80, 81: "阵雨"
        case 82: "强阵雨"
        case 85, 86: "阵雪"
        case 95: "雷雨"
        case 96, 99: "雷雨伴冰雹"
        default: ""
        }
    }
}
