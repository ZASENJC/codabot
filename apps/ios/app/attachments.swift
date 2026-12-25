import UIKit
import PhotosUI
import QuickLook
import Speech
import AVFoundation
import Accelerate
import PDFKit
import UniformTypeIdentifiers

struct Attachment {
    static let countLimit = 8
    static let byteLimit = 60 * 1024 * 1024
    /// 与手机文档引擎的单文件上限一致。
    static let documentLimit = 32 * 1024 * 1024
    let name: String
    let mime: String
    let data: Data
    let path: String

    init(name: String, mime: String, data: Data) throws {
        guard !data.isEmpty, data.count <= Self.byteLimit else { throw ServiceError("附件为空或超过 60 MB") }
        self.data = data
        self.name = String(name.prefix(180))
        self.mime = mime
        let ext = (name as NSString).pathExtension
        let suffix = !ext.isEmpty && ext.count < 16 && ext.allSatisfy({ $0.isASCII && ($0.isLetter || $0.isNumber) }) ? ext : "bin"
        path = "assets/chat/\(UUID().uuidString.lowercased()).\(suffix)"
    }

    static func load(_ url: URL, local: Bool, documents: Bool) async throws -> Attachment {
        try await Task.detached(priority: .userInitiated) {
            let access = url.startAccessingSecurityScopedResource()
            defer { if access { url.stopAccessingSecurityScopedResource() } }
            let props = try url.resourceValues(forKeys: [.contentTypeKey, .fileSizeKey, .isRegularFileKey])
            guard props.isRegularFile == true, (props.fileSize ?? 0) <= Self.byteLimit else {
                throw ServiceError("文件超过 60 MB")
            }
            let bytes = try Data(contentsOf: url, options: .mappedIfSafe)
            let inferred = UTType(filenameExtension: url.pathExtension)
            let type = props.contentType ?? inferred ?? .data
            if type.conforms(to: .image) {
                guard let jpg = UIImage(data: bytes)?.jpegData(compressionQuality: 0.88) else { throw ServiceError("无法读取这张图片") }
                return try Attachment(name: url.deletingPathExtension().lastPathComponent + ".jpg", mime: "image/jpeg", data: jpg)
            }
            let office = ["docx", "xlsx", "pptx"].contains(url.pathExtension.lowercased())
            if local && documents && (office || type.conforms(to: .pdf)) {
                guard bytes.count <= Self.documentLimit else { throw ServiceError("手机上的文档不能超过 32 MB") }
                return try Attachment(name: url.lastPathComponent, mime: type.preferredMIMEType ?? "application/octet-stream", data: bytes)
            }
            if local && type.conforms(to: .pdf) {
                guard let text = PDFDocument(data: bytes)?.string?.trimmed.nilIfEmpty, text.utf16.count <= 100000 else {
                    throw ServiceError("PDF 过大或不含文字")
                }
                return try Attachment(name: url.lastPathComponent + ".txt", mime: "text/plain", data: Data(text.utf8))
            }
            let isText = type.conforms(to: .text) || type.conforms(to: .json) || type.conforms(to: .sourceCode)
            if local && !isText { throw ServiceError("本机不支持此格式") }
            if isText && (String(data: bytes, encoding: .utf8)?.utf16.count ?? Int.max) > 100000 {
                throw ServiceError("文本需为 UTF-8 且不超过十万字")
            }
            let mime = type.preferredMIMEType ?? inferred?.preferredMIMEType ?? "application/octet-stream"
            return try Attachment(name: url.lastPathComponent, mime: isText ? "text/plain" : mime, data: bytes)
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
    static func make(_ data: Data, name: String) async throws -> Preview {
        let url = try await Task.detached(priority: .userInitiated) {
            let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
            let title = (name as NSString).lastPathComponent
            let url = folder.appendingPathComponent(["", ".", "..", "/"].contains(title) ? "附件" : title)
            do { try data.write(to: url, options: [.atomic, .completeFileProtection]) }
            catch { try? FileManager.default.removeItem(at: folder); throw error }
            return url
        }.value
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
    func attachmentMenu(remaining: Int, computer: Bool, documents: Bool, audio: Bool) -> UIMenu {
        var actions = [
            touchAction(title: "照片", image: icon("photo")) { [weak self] _ in
                guard let self, remaining > 0 else { return }
                var config = PHPickerConfiguration()
                config.filter = .images
                config.selectionLimit = remaining
                config.selection = .ordered
                let picker = PHPickerViewController(configuration: config)
                picker.delegate = self
                presentAttachmentPicker(picker)
            },
            touchAction(title: "文件", image: icon("folder")) { [weak self] _ in self?.pickFile([.data]) }
        ]
        if computer {
            if audio {
                actions.append(touchAction(title: "录制原声", image: icon("waveform.badge.mic")) { [weak self] _ in self?.recordClip() })
                actions.append(touchAction(title: "音频文件", image: icon("waveform")) { [weak self] _ in self?.pickFile([.audio]) })
            }
        }
        if documents {
            actions.append(touchAction(title: "PDF 与 Office 文档", image: icon("doc.richtext")) { [weak self] _ in
                // 手机文档引擎只读新格式，旧格式由电脑处理。
                let office = (["docx", "xlsx", "pptx"] + (computer ? ["doc", "xls", "ppt"] : [])).compactMap { UTType(filenameExtension: $0) }
                self?.pickFile([.pdf] + office)
            })
        }
        return UIMenu(children: actions)
    }

    private func pickFile(_ types: [UTType]) {
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: types, asCopy: true)
        picker.allowsMultipleSelection = true
        picker.delegate = self
        presentAttachmentPicker(picker)
    }

    func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
        picker.dismiss(animated: true)
        importAttachments(from: picker, items: results) { result in
            let bytes: Data = try await withCheckedThrowingContinuation { continuation in
                result.itemProvider.loadObject(ofClass: UIImage.self) { item, error in
                    guard let jpeg = (item as? UIImage)?.jpegData(compressionQuality: 0.88) else {
                        continuation.resume(throwing: error ?? ServiceError("照片读取失败"))
                        return
                    }
                    continuation.resume(returning: jpeg)
                }
            }
            return try Attachment(name: "照片.jpg", mime: "image/jpeg", data: bytes)
        }
    }

    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        let local = api.device == nil, documents = !room && callsTools
        importAttachments(from: controller, items: urls) { try await Attachment.load($0, local: local, documents: documents) }
    }
}
