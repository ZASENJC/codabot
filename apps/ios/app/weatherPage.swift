import UIKit

/// 天气详情：实况、逐时、逐日与数据来源，内容只取自工具结果。
final class WeatherPage: UIViewController {
    private let report: Record
    private let stack = UIStackView()

    init(_ place: String, report: Record) {
        self.report = report
        super.init(nibName: nil, bundle: nil)
        title = place.nilIfEmpty ?? "天气"
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemGroupedBackground
        let scroll = UIScrollView()
        scroll.alwaysBounceVertical = true
        stack.axis = .vertical; stack.spacing = 12
        scroll.translatesAutoresizingMaskIntoConstraints = false
        stack.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(scroll); scroll.addSubview(stack)
        NSLayoutConstraint.activate([
            scroll.leadingAnchor.constraint(equalTo: view.leadingAnchor), scroll.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            scroll.topAnchor.constraint(equalTo: view.topAnchor), scroll.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            stack.leadingAnchor.constraint(equalTo: scroll.frameLayoutGuide.leadingAnchor, constant: 16),
            stack.trailingAnchor.constraint(equalTo: scroll.frameLayoutGuide.trailingAnchor, constant: -16),
            stack.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor, constant: 4),
            stack.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor, constant: -28)
        ])
        showCurrent(); showMetrics(); showHours(); showDays(); showSource()
    }

    private func label(_ text: String, _ style: UIFont.TextStyle, _ color: UIColor = .label) -> UILabel {
        let label = UILabel()
        label.text = text; label.font = .preferredFont(forTextStyle: style); label.adjustsFontForContentSizeCategory = true
        label.textColor = color
        return label
    }

    private func degree(_ value: Any?) -> String {
        let text = AmapText.string(value)
        return text.isEmpty ? "" : text + "°"
    }

    private func card(_ content: UIView, inset: CGFloat = 14) {
        let panel = UIView()
        panel.backgroundColor = .secondarySystemGroupedBackground
        panel.layer.cornerRadius = 18; panel.layer.cornerCurve = .continuous; panel.clipsToBounds = true
        content.translatesAutoresizingMaskIntoConstraints = false
        panel.addSubview(content)
        NSLayoutConstraint.activate([
            content.leadingAnchor.constraint(equalTo: panel.leadingAnchor, constant: inset), content.trailingAnchor.constraint(equalTo: panel.trailingAnchor, constant: -inset),
            content.topAnchor.constraint(equalTo: panel.topAnchor, constant: 12), content.bottomAnchor.constraint(equalTo: panel.bottomAnchor, constant: -12)
        ])
        stack.addArrangedSubview(panel)
    }

    private func showCurrent() {
        let today = report.rows("forecasts").first ?? [:]
        let now = degree(report["temperature"])
        let big = label(now.isEmpty ? degree(today["daytemp"]) : now, .largeTitle)
        big.font = UIFontMetrics(forTextStyle: .largeTitle).scaledFont(for: .systemFont(ofSize: 56, weight: .light))
        let range = [degree(today["daytemp"]), degree(today["nighttemp"])].filter { !$0.isEmpty }.joined(separator: " / ")
        let sky = label([report.text("weather").nilIfEmpty ?? today.text("dayweather"), range].filter { !$0.isEmpty }.joined(separator: " · "), .headline, .secondaryLabel)
        for item in [big, sky] { item.textAlignment = .center; item.numberOfLines = 0 }
        let head = UIStackView(arrangedSubviews: [big, sky])
        head.axis = .vertical; head.spacing = 2
        stack.addArrangedSubview(head)
        stack.setCustomSpacing(18, after: head)
    }

    private func showMetrics() {
        let today = report.rows("forecasts").first ?? [:]
        func value(_ source: Record, _ key: String, _ unit: String) -> String {
            let text = AmapText.string(source[key])
            return text.isEmpty ? "" : text + unit
        }
        let wind = [direction, value(report, "windScale", " 级").nilIfEmpty ?? value(report, "windKmh", " km/h")].filter { !$0.isEmpty }.joined(separator: " ")
        let uv = value(report, "uvIndex", "").nilIfEmpty ?? value(today, "uvIndex", "")
        let sun = [today.text("sunrise"), today.text("sunset")].filter { !$0.isEmpty }.joined(separator: " / ")
        let rows = [("体感", degree(report["feelsLike"])), ("湿度", value(report, "humidityPercent", "%")), ("风", wind),
                    ("紫外线", uv), ("气压", value(report, "pressureHpa", " hPa")), ("能见度", value(report, "visibilityKm", " km")),
                    ("降水概率", value(today, "rainPercent", "%")), ("日出 / 日落", sun)].filter { !$0.1.isEmpty }
        guard !rows.isEmpty else { return }
        let grid = UIStackView()
        grid.axis = .vertical; grid.spacing = 14
        for start in stride(from: 0, to: rows.count, by: 2) {
            let line = UIStackView()
            line.distribution = .fillEqually; line.spacing = 12
            for index in start..<(start + 2) {
                guard rows.indices.contains(index) else { line.addArrangedSubview(UIView()); continue }
                let value = label(rows[index].1, .body)
                value.numberOfLines = 0
                let cell = UIStackView(arrangedSubviews: [label(rows[index].0, .caption1, .secondaryLabel), value])
                cell.axis = .vertical; cell.spacing = 2
                line.addArrangedSubview(cell)
            }
            grid.addArrangedSubview(line)
        }
        card(grid)
    }

    private var direction: String {
        guard let degrees = Double(AmapText.string(report["windFrom"])), (0...360).contains(degrees) else { return "" }
        return ["北", "东北", "东", "东南", "南", "西南", "西", "西北"][Int((degrees / 45).rounded()) % 8] + "风"
    }

    private func showHours() {
        let hours = report.rows("hours")
        guard !hours.isEmpty else { return }
        let rains = hours.map { AmapText.string($0["rainPercent"]) }.map { $0 == "0" ? "" : $0 }
        let wet = rains.contains { !$0.isEmpty }
        let row = UIStackView()
        row.spacing = 18; row.alignment = .top
        for (hour, rain) in zip(hours, rains) {
            let column = UIStackView(arrangedSubviews: [
                label(hour.text("time"), .caption1, .secondaryLabel), label(degree(hour["temperature"]), .headline), label(hour.text("weather"), .caption1)
            ])
            if wet { column.addArrangedSubview(label(rain.isEmpty ? " " : rain + "%", .caption2, .systemBlue)) }
            column.axis = .vertical; column.alignment = .center; column.spacing = 4
            row.addArrangedSubview(column)
        }
        let rail = UIScrollView()
        rail.showsHorizontalScrollIndicator = false; rail.alwaysBounceHorizontal = true
        rail.contentInset = .init(top: 0, left: 14, bottom: 0, right: 14)
        row.translatesAutoresizingMaskIntoConstraints = false
        rail.addSubview(row)
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: rail.contentLayoutGuide.leadingAnchor), row.trailingAnchor.constraint(equalTo: rail.contentLayoutGuide.trailingAnchor),
            row.topAnchor.constraint(equalTo: rail.contentLayoutGuide.topAnchor), row.bottomAnchor.constraint(equalTo: rail.contentLayoutGuide.bottomAnchor),
            row.heightAnchor.constraint(equalTo: rail.frameLayoutGuide.heightAnchor)
        ])
        card(rail, inset: 0)
    }

    private func showDays() {
        let days = report.rows("forecasts")
        guard !days.isEmpty else { return }
        let list = UIStackView()
        list.axis = .vertical; list.spacing = 14
        for day in days {
            let name = label([day.text("day"), String(day.text("date").suffix(5))].filter { !$0.isEmpty }.joined(separator: " "), .body)
            let skies = [day.text("dayweather"), day.text("nightweather")].filter { !$0.isEmpty }
            let rain = AmapText.string(day["rainPercent"])
            let sky = label((skies.count == 2 && skies[0] == skies[1] ? [skies[0]] : skies).joined(separator: "转")
                + (rain.isEmpty || rain == "0" ? "" : " · \(rain)%"), .subheadline, .secondaryLabel)
            let range = label([degree(day["daytemp"]), degree(day["nighttemp"])].filter { !$0.isEmpty }.joined(separator: " / "), .body)
            sky.numberOfLines = 0
            range.setContentCompressionResistancePriority(.required, for: .horizontal); range.setContentHuggingPriority(.required, for: .horizontal)
            name.widthAnchor.constraint(greaterThanOrEqualToConstant: 48).isActive = true
            name.setContentHuggingPriority(.required, for: .horizontal)
            let line = UIStackView(arrangedSubviews: [name, sky, range])
            line.spacing = 12; line.alignment = .firstBaseline
            list.addArrangedSubview(line)
        }
        card(list)
    }

    private func showSource() {
        let source = report.text("source")
        guard !source.isEmpty else { return }
        let list = UIStackView()
        list.axis = .vertical; list.spacing = 6; list.alignment = .leading
        var time = ""
        if let date = ISO8601DateFormatter().date(from: report.text("updatedAt")) {
            time = " · " + date.formatted(.dateTime.month().day().hour().minute()) + " 更新"
        }
        list.addArrangedSubview(label("数据来自 " + source + time, .footnote, .secondaryLabel))
        // 归因信息按来源方要求原样显示。
        for address in [report.text("link")] + (report["sourceLinks"] as? [String] ?? []) where !address.isEmpty {
            guard let url = URL(string: address), url.scheme == "https" else {
                let note = label(address, .caption1, .secondaryLabel)
                note.numberOfLines = 0
                list.addArrangedSubview(note)
                continue
            }
            var setup = UIButton.Configuration.plain()
            setup.contentInsets = .zero; setup.titleLineBreakMode = .byTruncatingMiddle
            var name = AttributedString(address.replacingOccurrences(of: "https://", with: "").trimmingCharacters(in: ["/"]))
            name.font = .preferredFont(forTextStyle: .caption1)
            setup.attributedTitle = name
            list.addArrangedSubview(UIButton(configuration: setup, primaryAction: touchAction { _ in UIApplication.shared.open(url) }))
        }
        stack.addArrangedSubview(list)
    }
}

/// 工具结果里的数字可能是数值或文本。
enum AmapText {
    static func string(_ value: Any?) -> String {
        if let text = value as? String { return text }
        return (value as? NSNumber)?.stringValue ?? ""
    }
}
