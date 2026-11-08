import Foundation
import AVFoundation
import Speech

// 只接收宿主已授权的音频路径；音频解码和转写由系统框架处理，不采集麦克风。
@main
struct AudioTranscriber {
  static func output(_ value: [String: Any]) {
    guard let data = try? JSONSerialization.data(withJSONObject: value) else { return }
    FileHandle.standardOutput.write(data)
    FileHandle.standardOutput.write(Data([10]))
  }

  static func main() async {
    guard #available(macOS 26.0, *) else {
      output(["supported": false, "error": "本机音频转写需要 macOS 26 或更高版本"])
      return
    }
    do {
      try await run()
    } catch {
      output(["error": error.localizedDescription])
      exit(1)
    }
  }

  @available(macOS 26.0, *)
  static func run() async throws {
    let args = Array(CommandLine.arguments.dropFirst())
    guard args.count == 2 else { throw failure("音频转写参数无效") }
    guard SpeechTranscriber.isAvailable,
      let locale = await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: args[1])) else {
      output(["supported": false, "error": "系统暂不支持所选语言的本机音频转写"])
      return
    }
    if args[0] == "--status" {
      output(["supported": true, "locale": locale.identifier])
      return
    }
    let audio = try AVAudioFile(forReading: URL(fileURLWithPath: args[0]))
    let seconds = Double(audio.length) / audio.processingFormat.sampleRate
    guard seconds.isFinite, seconds > 0, seconds <= 1200 else { throw failure("音频长度须在 20 分钟以内") }
    let transcriber = SpeechTranscriber(locale: locale, preset: .transcription)
    if let installation = try await AssetInventory.assetInstallationRequest(supporting: [transcriber]) {
      try await installation.downloadAndInstall()
    }
    let analyzer = SpeechAnalyzer(modules: [transcriber])
    let result = Task {
      var parts: [String] = []
      for try await item in transcriber.results {
        if item.isFinal { parts.append(String(item.text.characters)) }
      }
      return parts.joined().trimmingCharacters(in: .whitespacesAndNewlines)
    }
    do {
      if let end = try await analyzer.analyzeSequence(from: audio) {
        try await analyzer.finalizeAndFinish(through: end)
      } else {
        await analyzer.cancelAndFinishNow()
        throw failure("音频中没有可读取的内容")
      }
      let text = try await result.value
      guard !text.isEmpty else { throw failure("音频中未识别到清晰的人声") }
      output(["text": text])
    } catch {
      result.cancel()
      await analyzer.cancelAndFinishNow()
      throw error
    }
  }

  static func failure(_ message: String) -> NSError {
    NSError(domain: "CodaAudioTranscription", code: 1, userInfo: [NSLocalizedDescriptionKey: message])
  }
}
