import UIKit
import AVFoundation

/// 原声和系统听写使用不同入口。只在按下录音后打开麦克风，确认后才把 WAV 交给附件草稿。
final class VoiceClipPage: UIViewController {
    var accept: ((VoiceClipPage, Attachment) throws -> Void)?
    private let light = ComposerLight()
    private let clock = UILabel()
    private let hint = UILabel()
    private let capture = UIButton(configuration: .glass())
    private let preview = UIButton(configuration: .glass())
    private let keep = UIButton(configuration: .prominentGlass())
    private var timer: Task<Void, Never>?
    private var permission: Task<Void, Never>?
    private var recorder: AVAudioRecorder?
    private var player: AVAudioPlayer?
    private var activeSession = false
    private var clip: Attachment?
    private var duration: TimeInterval = 0
    private let limit: TimeInterval = 120
    private var temporary: URL?

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        let heading = UILabel()
        heading.text = "录制原声"
        heading.font = .preferredFont(forTextStyle: .headline)
        heading.adjustsFontForContentSizeCategory = true
        heading.numberOfLines = 0
        heading.accessibilityTraits = .header
        let close = UIButton(configuration: .glass())
        close.configuration?.image = icon("xmark")
        close.accessibilityLabel = "取消并丢弃录音"
        close.addAction(touchAction { [weak self] _ in self?.discard() }, for: .touchUpInside)
        let header = UIStackView(arrangedSubviews: [heading, close])
        header.spacing = 16
        header.alignment = .center
        header.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(header)

        let scroll = UIScrollView()
        scroll.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(scroll)
        let display = UIView()
        display.clipsToBounds = true
        display.layer.cornerCurve = .continuous
        display.layer.cornerRadius = 28
        display.backgroundColor = .secondarySystemBackground
        light.translatesAutoresizingMaskIntoConstraints = false
        display.addSubview(light)
        clock.translatesAutoresizingMaskIntoConstraints = false
        clock.textAlignment = .center
        clock.adjustsFontForContentSizeCategory = true
        clock.font = UIFontMetrics(forTextStyle: .largeTitle).scaledFont(for: .monospacedDigitSystemFont(ofSize: 42, weight: .medium))
        clock.adjustsFontSizeToFitWidth = true
        clock.minimumScaleFactor = 0.46
        display.addSubview(clock)
        hint.textAlignment = .center
        hint.font = .preferredFont(forTextStyle: .subheadline)
        hint.adjustsFontForContentSizeCategory = true
        hint.numberOfLines = 0
        hint.textColor = .secondaryLabel
        for button in [close, capture, preview, keep] {
            button.configuration?.imagePadding = 8
            button.configuration?.buttonSize = .large
            button.configuration?.titleLineBreakMode = .byWordWrapping
            button.heightAnchor.constraint(greaterThanOrEqualToConstant: 48).isActive = true
        }
        close.setContentHuggingPriority(.required, for: .horizontal)
        close.widthAnchor.constraint(greaterThanOrEqualToConstant: 48).isActive = true
        capture.addAction(UIAction { [weak self] _ in self?.record() }, for: .touchUpInside)
        preview.addAction(UIAction { [weak self] _ in self?.listen() }, for: .touchUpInside)
        keep.configuration?.title = "加入草稿"
        keep.configuration?.image = icon("plus")
        keep.accessibilityHint = "把原声作为附件加入当前对话，稍后可预览或移除"
        keep.addAction(UIAction { [weak self] _ in
            guard let self, let clip, let action = accept, recorder == nil, permission == nil else { return }
            stopPlayback()
            do {
                try action(self, clip)
                TouchFeedback.play(.success, from: self)
                accept = nil
                dismiss(animated: true)
            } catch {
                TouchFeedback.play(.error, from: self)
                update(error.localizedDescription)
                UIAccessibility.post(notification: .announcement, argument: error.localizedDescription)
            }
        }, for: .touchUpInside)
        let content = UIStackView(arrangedSubviews: [display, hint, capture, preview, keep])
        content.axis = .vertical
        content.spacing = 12
        content.translatesAutoresizingMaskIntoConstraints = false
        scroll.addSubview(content)
        let safe = view.safeAreaLayoutGuide, guide = scroll.contentLayoutGuide
        NSLayoutConstraint.activate([
            header.topAnchor.constraint(equalTo: safe.topAnchor, constant: 18),
            header.leadingAnchor.constraint(equalTo: safe.leadingAnchor, constant: 24),
            header.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -20),
            scroll.topAnchor.constraint(equalTo: header.bottomAnchor, constant: 8),
            scroll.leadingAnchor.constraint(equalTo: safe.leadingAnchor), scroll.trailingAnchor.constraint(equalTo: safe.trailingAnchor),
            scroll.bottomAnchor.constraint(equalTo: safe.bottomAnchor),
            content.topAnchor.constraint(equalTo: guide.topAnchor, constant: 6),
            content.bottomAnchor.constraint(equalTo: guide.bottomAnchor, constant: -20),
            content.leadingAnchor.constraint(equalTo: guide.leadingAnchor, constant: 24),
            content.trailingAnchor.constraint(equalTo: guide.trailingAnchor, constant: -24),
            content.widthAnchor.constraint(equalTo: scroll.frameLayoutGuide.widthAnchor, constant: -48),
            light.leadingAnchor.constraint(equalTo: display.leadingAnchor), light.trailingAnchor.constraint(equalTo: display.trailingAnchor),
            light.topAnchor.constraint(equalTo: display.topAnchor), light.bottomAnchor.constraint(equalTo: display.bottomAnchor),
            clock.leadingAnchor.constraint(equalTo: display.leadingAnchor, constant: 12),
            clock.trailingAnchor.constraint(equalTo: display.trailingAnchor, constant: -12),
            clock.topAnchor.constraint(equalTo: display.topAnchor, constant: 22),
            clock.bottomAnchor.constraint(equalTo: display.bottomAnchor, constant: -30),
            display.heightAnchor.constraint(greaterThanOrEqualToConstant: 120)
        ])
        for name in [UIApplication.willResignActiveNotification, AVAudioSession.interruptionNotification] {
            NotificationCenter.default.addObserver(self, selector: #selector(interrupted), name: name, object: nil)
        }
        NotificationCenter.default.addObserver(self, selector: #selector(cancelPermission), name: UIApplication.didEnterBackgroundNotification, object: nil)
        update()
    }

    private func update(_ message: String? = nil) {
        let recording = recorder != nil
        let playing = player != nil
        capture.isEnabled = permission == nil
        capture.configuration?.title = recording ? "停止录音" : clip == nil ? "开始录音" : "重新录制"
        capture.configuration?.image = icon(recording ? "stop.fill" : "record.circle")
        capture.configuration?.baseForegroundColor = .systemRed
        preview.configuration?.title = playing ? "停止试听" : "试听"
        preview.configuration?.image = icon(playing ? "stop.fill" : "play.fill")
        preview.isHidden = recording || clip == nil
        keep.isHidden = preview.isHidden
        keep.isEnabled = permission == nil
        preview.isEnabled = permission == nil
        hint.text = message ?? (recording ? "录音中 · 最长 2 分钟" : playing ? "正在试听" :
            clip == nil ? "保留原声，最长 2 分钟。录好后可以先试听。" : "原声将作为附件加入草稿，发送后由所选内核处理。")
        light.set(active: recording || playing, listening: recording)
        showTime(recording || playing ? 0 : duration)
    }

    private func showTime(_ seconds: TimeInterval) {
        let value = max(0, Int(seconds))
        clock.text = String(format: "%02d:%02d", value / 60, value % 60)
        clock.accessibilityLabel = "\(value / 60) 分 \(value % 60) 秒"
    }

    private func recordingFailed(_ message: String) {
        TouchFeedback.play(.error, from: self)
        let explanation = clip == nil ? message : message + "。保留了上一段录音，请试听确认后再加入草稿。"
        update(explanation)
        UIAccessibility.post(notification: .announcement, argument: explanation)
    }

    private func record() {
        if recorder != nil { finish(); return }
        guard permission == nil else { return }
        stopPlayback()
        permission = Task { [weak self] in
            let allowed = await AVAudioApplication.requestRecordPermission()
            guard let self, !Task.isCancelled else { return }
            permission = nil
            guard allowed else { recordingFailed("请在系统设置中允许使用麦克风"); return }
            guard viewIfLoaded?.window != nil, UIApplication.shared.applicationState == .active else { update(); return }
            do {
                TouchFeedback.play(.press, from: self)
                try activate(.record)
                let url = URL.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".wav")
                temporary = url
                let input = try AVAudioRecorder(url: url, settings: [
                    AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 24000.0, AVNumberOfChannelsKey: 1,
                    AVLinearPCMBitDepthKey: 16, AVLinearPCMIsFloatKey: false, AVLinearPCMIsBigEndianKey: false
                ])
                input.isMeteringEnabled = true
                guard input.prepareToRecord() else { throw ServiceError("无法准备录音") }
                try FileManager.default.setAttributes([.protectionKey: FileProtectionType.complete], ofItemAtPath: url.path)
                guard input.record(forDuration: limit) else { throw ServiceError("无法启动录音") }
                recorder = input
                update()
                track()
            } catch {
                releaseRecorder()
                recordingFailed("无法开始录音，请检查麦克风和本机存储空间")
            }
        }
        update("正在准备麦克风…")
    }

    private func track() {
        timer?.cancel()
        timer = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .milliseconds(100))
                guard !Task.isCancelled, let self else { return }
                if let recorder {
                    guard recorder.isRecording else {
                        // 计时任务自行收尾，避免释放音频时把当前任务标为已取消。
                        timer = nil
                        finish()
                        return
                    }
                    recorder.updateMeters()
                    light.adjustLevel(CGFloat((recorder.averagePower(forChannel: 0) + 54) / 46))
                    showTime(recorder.currentTime)
                } else if let player {
                    guard player.isPlaying else { stopPlayback(); return }
                    showTime(player.currentTime)
                } else { return }
            }
        }
    }

    private func finish() {
        guard let recorder, let temporary else { return }
        recorder.stop()
        self.recorder = nil
        releaseAudio()
        defer { releaseRecorder() }
        do {
            let bytes = try Data(contentsOf: temporary)
            let audio = try AVAudioFile(forReading: temporary)
            let length = Double(audio.length) / audio.processingFormat.sampleRate
            guard length.isFinite, length >= 0.25 else { recordingFailed("录音太短，请再试一次"); return }
            clip = try Attachment(name: "原声 \(Int(length.rounded(.up))) 秒.wav", mime: "audio/wav", data: bytes)
            duration = min(limit, length)
            TouchFeedback.play(.stop, from: self)
            if UIApplication.shared.applicationState == .active {
                sheetPresentationController?.animateChanges { self.sheetPresentationController?.selectedDetentIdentifier = .large }
            }
            update()
        } catch { recordingFailed("录音未能保存，请再试一次") }
    }

    private func listen() {
        guard let clip, recorder == nil, permission == nil else { return }
        if player != nil { stopPlayback(); TouchFeedback.play(.stop); return }
        do {
            try activate(.playback)
            let audio = try AVAudioPlayer(data: clip.data)
            guard audio.play() else { throw ServiceError("无法试听") }
            player = audio
            TouchFeedback.play(.tap)
            update()
            track()
        } catch { stopPlayback(); TouchFeedback.play(.error); update("无法试听，请检查音频输出设备") }
    }

    private func activate(_ category: AVAudioSession.Category) throws {
        let session = AVAudioSession.sharedInstance()
        try session.setCategory(category, mode: .default)
        try session.setActive(true)
        activeSession = true
    }

    private func releaseAudio() {
        timer?.cancel()
        timer = nil
        if activeSession {
            activeSession = false
            try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        }
    }

    private func stopPlayback() {
        player?.stop()
        player = nil
        releaseAudio()
        update()
    }

    private func releaseRecorder() {
        recorder?.stop()
        recorder = nil
        if let temporary { try? FileManager.default.removeItem(at: temporary) }
        temporary = nil
        releaseAudio()
    }

    @objc private func cancelPermission() {
        permission?.cancel()
        permission = nil
        update()
    }

    @objc private func interrupted() {
        if recorder != nil { finish() }
        else if player != nil { stopPlayback() }
    }

    private func clear() {
        accept = nil
        permission?.cancel()
        permission = nil
        player?.stop()
        player = nil
        releaseRecorder()
        clip = nil
    }

    func discard() {
        clear()
        dismiss(animated: true)
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        clear()
    }
}
