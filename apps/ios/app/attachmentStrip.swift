import UIKit

/// 草稿中的附件只按本次选择的标识操作。同名文件可以分别查看和移除。
final class AttachmentStrip: UIScrollView {
    var preview: ((String) -> Void)?
    var remove: ((String) -> Void)?
    private let row = UIStackView()
    private var showLast = false

    override init(frame: CGRect) {
        super.init(frame: frame)
        isHidden = true
        showsHorizontalScrollIndicator = false
        alwaysBounceVertical = false
        contentInsetAdjustmentBehavior = .never
        row.alignment = .center
        row.spacing = 8
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        let height = heightAnchor.constraint(equalToConstant: 66)
        height.priority = UILayoutPriority(999)
        let guide = contentLayoutGuide
        NSLayoutConstraint.activate([
            height,
            row.leadingAnchor.constraint(equalTo: guide.leadingAnchor),
            row.trailingAnchor.constraint(equalTo: guide.trailingAnchor),
            row.topAnchor.constraint(equalTo: guide.topAnchor, constant: 6),
            row.bottomAnchor.constraint(equalTo: guide.bottomAnchor, constant: -2)
        ])
    }
    required init?(coder: NSCoder) { nil }

    func display(_ files: [Attachment]) {
        let existing = row.arrangedSubviews.compactMap { $0 as? AttachmentChip }
        let previous = existing.map(\.path)
        let next = files.map(\.path)
        guard previous != next else { return }
        showLast = !previous.isEmpty && next.starts(with: previous)
        if !next.starts(with: previous) { contentOffset = .zero }
        existing.forEach { $0.removeFromSuperview() }
        isHidden = files.isEmpty
        for (i, file) in files.enumerated() {
            let item = existing.first { $0.path == file.path } ?? makeChip(file)
            item.updateLabels(file, number: i + 1)
            row.addArrangedSubview(item)
        }
        setNeedsLayout()
    }

    private func makeChip(_ file: Attachment) -> AttachmentChip {
        let item = AttachmentChip(file)
        let path = file.path
        item.open.addAction(touchAction { [weak self] _ in self?.preview?(path) }, for: .primaryActionTriggered)
        item.close.addAction(touchAction(.stop) { [weak self] _ in self?.remove?(path) }, for: .primaryActionTriggered)
        return item
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard showLast, !bounds.isEmpty, let last = row.arrangedSubviews.last else { return }
        showLast = false
        scrollRectToVisible(last.convert(last.bounds, to: self), animated: !UIAccessibility.isReduceMotionEnabled)
    }
}

private final class AttachmentChip: UIView {
    let path: String
    let open = UIButton(type: .system)
    let close = UIButton(type: .system)
    private let title = UILabel()
    private let detail = UILabel()

    init(_ file: Attachment) {
        path = file.path
        super.init(frame: .zero)
        backgroundColor = .tertiarySystemFill
        layer.cornerRadius = 15
        layer.cornerCurve = .continuous
        let image = UIImageView()
        image.contentMode = .scaleAspectFit
        image.image = icon(file.mime.hasPrefix("audio/") ? "waveform" : "doc.text")
        image.tintColor = .secondaryLabel
        image.layer.cornerRadius = 10
        image.layer.cornerCurve = .continuous
        image.clipsToBounds = true
        if file.mime.hasPrefix("image/"), let photo = UIImage(data: file.data) {
            image.image = icon("photo")
            Task { [weak image] in
                guard let thumb = await photo.byPreparingThumbnail(ofSize: CGSize(width: 180, height: 180)) else { return }
                image?.contentMode = .scaleAspectFill
                image?.image = thumb
            }
        }
        title.font = .preferredFont(forTextStyle: .subheadline)
        title.adjustsFontForContentSizeCategory = true
        title.lineBreakMode = .byTruncatingMiddle
        title.adjustsFontSizeToFitWidth = true
        title.minimumScaleFactor = 0.85
        detail.font = .preferredFont(forTextStyle: .caption1)
        detail.adjustsFontForContentSizeCategory = true
        detail.textColor = .secondaryLabel
        detail.adjustsFontSizeToFitWidth = true
        detail.minimumScaleFactor = 0.8
        let labels = UIStackView(arrangedSubviews: [title, detail])
        labels.axis = .vertical
        labels.spacing = 2
        let content = UIStackView(arrangedSubviews: [image, labels])
        content.spacing = 8
        content.alignment = .center
        content.isUserInteractionEnabled = false
        content.accessibilityElementsHidden = true
        content.translatesAutoresizingMaskIntoConstraints = false
        addSubview(content)
        open.accessibilityHint = "预览附件"
        close.tintColor = .secondaryLabel
        close.setImage(icon("xmark.circle.fill"), for: .normal)
        for button in [open, close] {
            button.translatesAutoresizingMaskIntoConstraints = false
            addSubview(button)
        }
        let compact = file.mime.hasPrefix("image/")
        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: 58),
            widthAnchor.constraint(equalToConstant: compact ? 158 : 204),
            image.widthAnchor.constraint(equalToConstant: 44),
            image.heightAnchor.constraint(equalToConstant: 44),
            content.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 7),
            content.centerYAnchor.constraint(equalTo: centerYAnchor),
            content.topAnchor.constraint(greaterThanOrEqualTo: topAnchor, constant: 3),
            content.trailingAnchor.constraint(equalTo: close.leadingAnchor),
            open.leadingAnchor.constraint(equalTo: leadingAnchor),
            open.topAnchor.constraint(equalTo: topAnchor), open.bottomAnchor.constraint(equalTo: bottomAnchor),
            open.trailingAnchor.constraint(equalTo: close.leadingAnchor),
            close.widthAnchor.constraint(equalToConstant: 44),
            close.topAnchor.constraint(equalTo: topAnchor), close.bottomAnchor.constraint(equalTo: bottomAnchor),
            close.trailingAnchor.constraint(equalTo: trailingAnchor)
        ])
    }
    required init?(coder: NSCoder) { nil }

    func updateLabels(_ file: Attachment, number: Int) {
        let size = ByteCountFormatter.string(fromByteCount: Int64(file.data.count), countStyle: .file)
        let photo = file.mime.hasPrefix("image/")
        title.text = photo ? "图片 \(number)" : file.name
        detail.text = photo ? size : "\(number) · \(size)"
        let name = "附件 \(number)，\(file.name)"
        open.accessibilityLabel = name
        open.accessibilityValue = size
        close.accessibilityLabel = "移除\(name)"
    }
}
