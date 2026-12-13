import UIKit

/// 品牌只影响展示。匹配表与桌面模型菜单共用，模型能力仍以当前执行端目录为准。
enum ModelIcon {
    private static let prefixes: [(name: String, brand: String)] = {
        guard let file = Bundle.main.url(forResource: "modelAliases", withExtension: "json"),
              let data = try? Data(contentsOf: file),
              let aliases = try? JSONDecoder().decode([String: [String]].self, from: data) else { return [] }
        return aliases.flatMap { brand, names in names.map { (name: $0, brand: brand) } }
            .sorted { $0.name.count > $1.name.count }
    }()

    static func image(for model: String) -> UIImage? {
        var id = model.trimmed
        if id.hasPrefix("custom:") {
            id = id.split(separator: ":", maxSplits: 2).last.map(String.init) ?? ""
        }
        let parts = id.lowercased().replacingOccurrences(of: #"[_.\s]+"#, with: "-", options: .regularExpression)
        for part in parts.split(separator: "/").reversed() {
            let alias = prefixes.first { item in
                guard part.hasPrefix(item.name) else { return false }
                guard let next = part.dropFirst(item.name.count).first else { return true }
                return "-:@".contains(next) || next.isNumber
            }
            let brand = alias?.brand ?? String(part.prefix { $0.isASCII && $0.isLetter })
            guard !brand.isEmpty, brand.count <= 32 else { continue }
            if let image = UIImage(named: "model" + brand.capitalized) { return image }
        }
        return nil
    }
}
