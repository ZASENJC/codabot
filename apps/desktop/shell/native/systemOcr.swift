import Foundation
import CoreGraphics
import ImageIO
import PDFKit
import UniformTypeIdentifiers
import Vision

// macOS 13.0+ 系统级 OCR 辅助程序：调用 Vision (VNRecognizeTextRequest / Live Text) 与 PDFKit。
// 只接收宿主已授权的本地文件路径；全部识别在本机离线完成，不发起网络请求。
@main
struct SystemOcr {
  struct PageOutput: Encodable {
    let page: Int
    let text: String
    let confidence: Double
    let lineCount: Int
    let imageFile: String?
  }

  struct PdfOutput: Encodable {
    let ok: Bool
    let pageCount: Int
    let language: String
    let pages: [PageOutput]
  }

  struct ImageOutput: Encodable {
    let ok: Bool
    let language: String
    let text: String
    let confidence: Double
    let lineCount: Int
  }

  struct StatusOutput: Encodable {
    let supported: Bool
    let engine: String
    let platform: String
    let label: String
    let languages: [String]
  }

  struct ErrorOutput: Encodable {
    let ok: Bool
    let error: String
  }

  struct TextLine {
    let text: String
    let confidence: Float
    let minX: CGFloat
    let maxX: CGFloat
    let midY: CGFloat
    let height: CGFloat
  }

  static func writeJson<T: Encodable>(_ value: T) {
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.withoutEscapingSlashes]
    guard let data = try? encoder.encode(value) else { return }
    FileHandle.standardOutput.write(data)
    FileHandle.standardOutput.write(Data([10]))
  }

  static func fail(_ message: String) -> Never {
    writeJson(ErrorOutput(ok: false, error: message))
    exit(1)
  }

  static func main() {
    let args = Array(CommandLine.arguments.dropFirst())
    guard let command = args.first else {
      fail("缺少命令参数（支持 --status / --image / --pdf）")
    }
    switch command {
    case "--status":
      runStatus()
    case "--image":
      runImage(Array(args.dropFirst()))
    case "--pdf":
      runPdf(Array(args.dropFirst()))
    default:
      fail("不支持的命令参数：\(command)")
    }
  }

  static func makeRequest(language: String) -> VNRecognizeTextRequest {
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    request.usesLanguageCorrection = true
    if #available(macOS 13.0, *) {
      request.revision = VNRecognizeTextRequestRevision3
    }
    let normalized = language.trimmingCharacters(in: .whitespacesAndNewlines)
    if normalized.isEmpty || normalized == "auto" {
      if #available(macOS 13.0, *) {
        request.automaticallyDetectsLanguage = true
      }
      request.recognitionLanguages = ["zh-Hans", "zh-Hant", "en-US", "ja-JP", "ko-KR", "fr-FR", "ru-RU"]
    } else {
      if #available(macOS 13.0, *) {
        request.automaticallyDetectsLanguage = false
      }
      if normalized == "zh-Hans" || normalized == "zh-Hant" {
        request.recognitionLanguages = [normalized, "en-US"]
      } else {
        request.recognitionLanguages = [normalized]
      }
    }
    return request
  }

  static func runStatus() {
    let request = makeRequest(language: "auto")
    let supported = (try? request.supportedRecognitionLanguages()) ?? ["zh-Hans", "zh-Hant", "en-US"]
    var languages = ["auto"]
    for preferred in ["zh-Hans", "zh-Hant", "en-US", "ja-JP", "ko-KR", "fr-FR", "ru-RU"] {
      if supported.contains(preferred) && !languages.contains(preferred) {
        languages.append(preferred)
      }
    }
    writeJson(StatusOutput(
      supported: true,
      engine: "macosVision",
      platform: "darwin",
      label: "macOS 实况文本 (Vision)",
      languages: languages
    ))
  }

  static func parseOption(_ args: [String], flag: String) -> String? {
    guard let index = args.firstIndex(of: flag), index + 1 < args.count else { return nil }
    return args[index + 1]
  }

  static func recognizeImage(_ cgImage: CGImage, language: String) throws -> (String, Double, Int) {
    let request = makeRequest(language: language)
    let handler = VNImageRequestHandler(cgImage: cgImage, options: [:])
    try handler.perform([request])
    let observations = request.results ?? []
    var lines: [TextLine] = []
    lines.reserveCapacity(observations.count)
    for obs in observations {
      guard let candidate = obs.topCandidates(1).first else { continue }
      let text = candidate.string.trimmingCharacters(in: .whitespacesAndNewlines)
      if text.isEmpty { continue }
      let box = obs.boundingBox
      // 跳过左侧/右侧大幅竖向旋转水印（如 arXiv 边栏竖字），避免干扰正文行高与阅读序。
      if box.height > 0.14 && box.height > box.width * 2.2 {
        continue
      }
      lines.append(TextLine(
        text: text,
        confidence: candidate.confidence,
        minX: box.minX,
        maxX: box.maxX,
        midY: box.midY,
        height: min(max(box.height, 0.008), 0.06)
      ))
    }
    if lines.isEmpty {
      return ("", 0.0, 0)
    }

    // 简单双栏感知：若存在明显左右分栏（左栏 maxX < 0.49 且右栏 minX > 0.51 且各至少 5 行），先排左栏再排右栏。
    let fullWidth = lines.filter { $0.minX < 0.42 && $0.maxX > 0.58 }
    let leftCol = lines.filter { $0.maxX <= 0.505 }
    let rightCol = lines.filter { $0.minX >= 0.495 }
    let ordered: [TextLine]
    if leftCol.count >= 5 && rightCol.count >= 5 && fullWidth.count <= max(4, lines.count / 5) {
      let header = fullWidth.filter { $0.midY >= 0.72 }.sorted { $0.midY > $1.midY }
      let footer = fullWidth.filter { $0.midY < 0.72 }.sorted { $0.midY > $1.midY }
      let leftSorted = sortReadingOrder(leftCol)
      let rightSorted = sortReadingOrder(rightCol)
      ordered = header + leftSorted + rightSorted + footer
    } else {
      ordered = sortReadingOrder(lines)
    }

    let text = assembleParagraphs(ordered)
    let avgConf = ordered.reduce(0.0) { $0 + Double($1.confidence) } / Double(ordered.count)
    return (text, (avgConf * 1000).rounded() / 1000, ordered.count)
  }

  static func sortReadingOrder(_ items: [TextLine]) -> [TextLine] {
    // Vision 坐标系原点在左下角：midY 越大越靠上；同一行按 minX 从左到右排。
    return items.sorted { a, b in
      let rowTol = min(min(a.height, b.height) * 0.6, 0.025)
      if abs(a.midY - b.midY) <= rowTol {
        return a.minX < b.minX
      }
      return a.midY > b.midY
    }
  }

  static func isCjkScalar(_ scalar: UnicodeScalar) -> Bool {
    let v = scalar.value
    return (0x4E00...0x9FFF).contains(v)
      || (0x3400...0x4DBF).contains(v)
      || (0x3000...0x303F).contains(v)
      || (0xFF00...0xFFEF).contains(v)
  }

  static func joinSameRow(_ left: String, _ right: String) -> String {
    guard let last = left.unicodeScalars.last, let first = right.unicodeScalars.first else {
      return left + right
    }
    if isCjkScalar(last) && isCjkScalar(first) {
      return left + right
    }
    return left + " " + right
  }

  static func assembleParagraphs(_ lines: [TextLine]) -> String {
    guard !lines.isEmpty else { return "" }
    var rows: [(text: String, midY: CGFloat, height: CGFloat)] = []
    for item in lines {
      if var last = rows.last, abs(last.midY - item.midY) <= min(min(last.height, item.height) * 0.6, 0.025) {
        last.text = joinSameRow(last.text, item.text)
        last.midY = (last.midY + item.midY) * 0.5
        last.height = max(last.height, item.height)
        rows[rows.count - 1] = last
      } else {
        rows.append((item.text, item.midY, item.height))
      }
    }

    var output = ""
    for (idx, row) in rows.enumerated() {
      if idx == 0 {
        output = row.text
        continue
      }
      let prev = rows[idx - 1]
      let gap = prev.midY - row.midY
      let lineStep = max(prev.height, row.height)
      if gap > lineStep * 1.95 || gap < -lineStep * 2.0 {
        output += "\n\n" + row.text
      } else {
        output += "\n" + row.text
      }
    }
    return output
  }

  static func runImage(_ args: [String]) {
    guard let imagePath = args.first, !imagePath.isEmpty else {
      fail("缺少图片文件路径")
    }
    let language = parseOption(args, flag: "--lang") ?? "auto"
    let url = URL(fileURLWithPath: imagePath)
    guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
          let cgImage = CGImageSourceCreateImageAtIndex(source, 0, nil) else {
      fail("无法读取图片文件")
    }
    do {
      let (text, confidence, lineCount) = try recognizeImage(cgImage, language: language)
      writeJson(ImageOutput(
        ok: true,
        language: language,
        text: text,
        confidence: confidence,
        lineCount: lineCount
      ))
    } catch {
      fail("系统 OCR 识别失败：\(error.localizedDescription)")
    }
  }

  static func renderPdfPage(_ page: PDFPage, maxEdge: CGFloat) -> CGImage? {
    let bounds = page.bounds(for: .mediaBox)
    guard bounds.width > 0 && bounds.height > 0 else { return nil }
    // 默认按 ~2.5x（约 180 DPI）渲染以保障中文小字与标点识别清晰度，同时不超过 maxEdge。
    let longest = max(bounds.width, bounds.height)
    let scale = min(2.5, maxEdge / longest)
    let width = max(1, Int((bounds.width * scale).rounded()))
    let height = max(1, Int((bounds.height * scale).rounded()))

    guard let colorSpace = CGColorSpace(name: CGColorSpace.sRGB),
          let context = CGContext(
            data: nil,
            width: width,
            height: height,
            bitsPerComponent: 8,
            bytesPerRow: 0,
            space: colorSpace,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
          ) else {
      return nil
    }
    context.setFillColor(red: 1.0, green: 1.0, blue: 1.0, alpha: 1.0)
    context.fill(CGRect(x: 0, y: 0, width: width, height: height))
    context.interpolationQuality = .high
    context.scaleBy(x: scale, y: scale)
    context.translateBy(x: -bounds.origin.x, y: -bounds.origin.y)
    page.draw(with: .mediaBox, to: context)
    return context.makeImage()
  }

  static func writePng(_ image: CGImage, to url: URL) -> Bool {
    guard let dest = CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil) else {
      return false
    }
    CGImageDestinationAddImage(dest, image, nil)
    return CGImageDestinationFinalize(dest)
  }

  static func runPdf(_ args: [String]) {
    guard let pdfPath = args.first, !pdfPath.isEmpty else {
      fail("缺少 PDF 文件路径")
    }
    let language = parseOption(args, flag: "--lang") ?? "auto"
    let startArg = parseOption(args, flag: "--start").flatMap(Int.init) ?? 1
    let endArg = parseOption(args, flag: "--end").flatMap(Int.init)
    let renderDir = parseOption(args, flag: "--renderDir")
    let maxEdge = CGFloat(parseOption(args, flag: "--maxEdge").flatMap(Double.init) ?? 2048.0)

    let pdfUrl = URL(fileURLWithPath: pdfPath)
    guard let doc = PDFDocument(url: pdfUrl) else {
      fail("无法打开 PDF 文档")
    }
    let pageCount = doc.pageCount
    guard pageCount > 0 else {
      fail("PDF 不包含任何页面")
    }
    let startPage = max(1, min(startArg, pageCount))
    let endPage = max(startPage, min(endArg ?? pageCount, pageCount))

    let renderDirUrl: URL?
    if let dir = renderDir, !dir.isEmpty {
      let url = URL(fileURLWithPath: dir, isDirectory: true)
      try? FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
      renderDirUrl = url
    } else {
      renderDirUrl = nil
    }

    var results: [PageOutput] = []
    results.reserveCapacity(endPage - startPage + 1)

    for pageNum in startPage...endPage {
      autoreleasepool {
        guard let page = doc.page(at: pageNum - 1),
              let cgImage = renderPdfPage(page, maxEdge: maxEdge) else {
          results.append(PageOutput(page: pageNum, text: "", confidence: 0.0, lineCount: 0, imageFile: nil))
          return
        }
        var savedName: String? = nil
        if let dirUrl = renderDirUrl {
          let fileName = String(format: "page-%04d.png", pageNum)
          if writePng(cgImage, to: dirUrl.appendingPathComponent(fileName)) {
            savedName = fileName
          }
        }
        do {
          let (text, confidence, lineCount) = try recognizeImage(cgImage, language: language)
          results.append(PageOutput(
            page: pageNum,
            text: text,
            confidence: confidence,
            lineCount: lineCount,
            imageFile: savedName
          ))
        } catch {
          results.append(PageOutput(
            page: pageNum,
            text: "",
            confidence: 0.0,
            lineCount: 0,
            imageFile: savedName
          ))
        }
      }
    }

    writeJson(PdfOutput(
      ok: true,
      pageCount: pageCount,
      language: language,
      pages: results
    ))
  }
}
