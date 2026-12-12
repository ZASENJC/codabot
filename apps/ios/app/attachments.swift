import UIKit
import PhotosUI
import QuickLook
import Speech
import AVFoundation
import Accelerate
import PDFKit
import UniformTypeIdentifiers

struct Attachment {
    let name: String
    let mime: String
    let data: Data
    let path: String

    init(name: String, mime: String, data: Data) throws {
        guard !data.isEmpty, data.count <= 60 * 1024 * 1024 else { throw ServiceError("附件必须非空且不超过 60 MB") }
        self.data = data
        self.name = String(name.prefix(180))
        self.mime = mime
        let ext = (name as NSString).pathExtension
        let suffix = !ext.isEmpty && ext.count < 16 && ext.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber) }) ? ext : "bin"
        path = "assets/chat/\(UUID().uuidString.lowercased()).\(suffix)"
    }

    static func load(_ url: URL, local: Bool) async throws -> Attachment {
        try await Task.detached(priority: .userInitiated) {
            let access = url.startAccessingSecurityScopedResource()
            defer { if access { url.stopAccessingSecurityScopedResource() } }
            let props = try url.resourceValues(forKeys: [.contentTypeKey, .fileSizeKey, .isRegularFileKey])
            guard props.isRegularFile == true, (props.fileSize ?? 0) <= 60 * 1024 * 1024 else {
                throw ServiceError("请选择不超过 60 MB 的文件")
            }
            let bytes = try Data(contentsOf: url, options: .mappedIfSafe)
            let type = props.contentType ?? .data
            if type.conforms(to: .image) {
                guard let jpg = UIImage(data: bytes)?.jpegData(compressionQuality: 0.88) else { throw ServiceError("无法读取这张图片") }
                return try Attachment(name: url.deletingPathExtension().lastPathComponent + ".jpg", mime: "image/jpeg", data: jpg)
            }
            if local && type.conforms(to: .pdf) {
                guard let text = PDFDocument(data: bytes)?.string?.trimmed.nilIfEmpty, text.utf16.count <= 100000 else {
                    throw ServiceError("本机仅能提取十万字以内的文字 PDF，请改用电脑 Bot 或拆分文档")
                }
                return try Attachment(name: url.lastPathComponent + ".txt", mime: "text/plain", data: Data(text.utf8))
            }
            let isText = type.conforms(to: .text) || type.conforms(to: .json) || type.conforms(to: .sourceCode)
            if local && !isText { throw ServiceError("本机支持图片、文字 PDF 和文本文件，其他格式请切换电脑 Bot") }
            if isText && (String(data: bytes, encoding: .utf8)?.utf16.count ?? Int.max) > 100000 {
                throw ServiceError("文本附件需为 UTF-8，最多十万字")
            }
            return try Attachment(name: url.lastPathComponent, mime: isText ? "text/plain" : (type.preferredMIMEType ?? "application/octet-stream"), data: bytes)
        }.value
    }
}

extension API {
    func upload(_ items: [Attachment], directory: String) async throws -> [Record] {
        guard !items.isEmpty else { return [] }
        _ = try await json(.workspacesFilesMkdir, ["directory": directory, "path": "assets/chat", "recursive": true])
        var result: [Record] = []
        for item in items {
            let path = "assets/chat/\(UUID().uuidString.lowercased()).\((item.path as NSString).pathExtension)"
            _ = try await json(.workspacesFilesWrite, query: ["directory": directory, "path": path, "exclusive": "true"],
                               bytes: item.data)
            result.append(["name": item.name, "path": path, "mimeType": item.mime])
        }
        return result
    }
}

final class Preview: QLPreviewController, QLPreviewControllerDataSource {
    private var file: URL?
    static func make(_ data: Data, name: String) throws -> Preview {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        let title = (name as NSString).lastPathComponent
        let url = folder.appendingPathComponent(["", ".", "..", "/"].contains(title) ? "附件" : title)
        do { try data.write(to: url, options: [.atomic, .completeFileProtection]) }
        catch { try? FileManager.default.removeItem(at: folder); throw error }
        let controller = Preview()
        controller.file = url
        controller.dataSource = controller
        return controller
    }
    func numberOfPreviewItems(in controller: QLPreviewController) -> Int { file == nil ? 0 : 1 }
    func previewController(_ controller: QLPreviewController, previewItemAt index: Int) -> QLPreviewItem { file! as NSURL }
    deinit { if let file { try? FileManager.default.removeItem(at: file.deletingLastPathComponent()) } }
}

@MainActor
final class SpeechInput {
    private let engine = AVAudioEngine()
    private var recognition: SFSpeechRecognitionTask?
    private var input: SFSpeechAudioBufferRecognitionRequest?
    private var generation = UUID()
    private var installed = false
    var recording: Bool { input != nil }

    func begin(level: @escaping @MainActor (CGFloat) -> Void,
               update: @escaping (String?, Bool, Error?) -> Void) async throws {
        let id = UUID()
        generation = id
        let access = await withCheckedContinuation { resume in
            SFSpeechRecognizer.requestAuthorization { resume.resume(returning: $0) }
        }
        guard generation == id else { throw CancellationError() }
        guard access == .authorized, await AVAudioApplication.requestRecordPermission() else {
            throw ServiceError("请在系统设置中允许麦克风和语音识别")
        }
        guard generation == id, UIApplication.shared.applicationState == .active else { throw CancellationError() }
        guard let recognizer = SFSpeechRecognizer(locale: .current), recognizer.isAvailable else {
            throw ServiceError("系统语音识别暂时不可用")
        }
        let session = AVAudioSession.sharedInstance()
        try session.setCategory(.record, mode: .measurement)
        try session.setActive(true)
        let request = SFSpeechAudioBufferRecognitionRequest()
        request.shouldReportPartialResults = true
        if recognizer.supportsOnDeviceRecognition { request.requiresOnDeviceRecognition = true }
        input = request
        let node = engine.inputNode
        let format = node.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else {
            cancel()
            throw ServiceError("没有可用的麦克风")
        }
        node.installTap(onBus: 0, bufferSize: 2048, format: format) { buffer, _ in
            request.append(buffer)
            guard let samples = buffer.floatChannelData?.pointee, buffer.frameLength > 0 else { return }
            var rms: Float = 0
            vDSP_rmsqv(samples, 1, &rms, vDSP_Length(buffer.frameLength))
            let value = CGFloat((20 * log10(max(0.00001, rms)) + 55) / 45)
            Task { @MainActor in level(value) }
        }
        installed = true
        recognition = recognizer.recognitionTask(with: request) { [weak self] result, error in
            let text = result?.bestTranscription.formattedString
            let final = result?.isFinal == true || error != nil
            Task { @MainActor in
                guard let self, self.generation == id else { return }
                if final { self.cancel() }
                update(text, final, error)
            }
        }
        engine.prepare()
        do { try engine.start() } catch { cancel(); throw error }
    }

    func finish() {
        if installed {
            engine.stop()
            engine.inputNode.removeTap(onBus: 0)
            installed = false
        }
        input?.endAudio()
        if input != nil { try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation) }
        input = nil
    }

    func cancel() {
        generation = UUID()
        finish()
        recognition?.cancel()
        recognition = nil
    }
}

extension BotPage: PHPickerViewControllerDelegate, UIDocumentPickerDelegate {
    func pickPhoto() {
        var config = PHPickerConfiguration()
        config.filter = .images
        config.selectionLimit = 1
        let picker = PHPickerViewController(configuration: config)
        picker.delegate = self
        present(picker, animated: true)
    }
    func pickFile() {
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.data], asCopy: true)
        picker.delegate = self
        present(picker, animated: true)
    }
    func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
        picker.dismiss(animated: true)
        let origin = currentFile
        results.first?.itemProvider.loadObject(ofClass: UIImage.self) { [weak self] item, error in
            let data = (item as? UIImage)?.jpegData(compressionQuality: 0.88)
            Task { @MainActor [weak self] in
                guard let self, self.currentFile == origin else { return }
                do {
                    guard let data else { throw error ?? ServiceError("照片读取失败") }
                    try self.attach(Attachment(name: "照片.jpg", mime: "image/jpeg", data: data))
                } catch { self.showError(error) }
            }
        }
    }
    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        guard let url = urls.first else { return }
        let origin = currentFile
        performTask { [self] in
            let item = try await Attachment.load(url, local: api.device == nil)
            if currentFile == origin { try attach(item) }
        }
    }
}
