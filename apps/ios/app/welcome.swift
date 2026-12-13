import UIKit

/// 角色自己的问候与建议。选择建议只填入当前草稿，发送仍由用户决定。
final class Welcome: UIScrollView {
    private let content = UIStackView()
    private let avatar = UIImageView()
    private let name = UILabel()
    private let greeting = UILabel()
    private let suggestions = UIStackView()


    init(bot: Record, portraits: BotPortraits?, compose: @escaping (String) -> Void) {
        super.init(frame: .zero)
        let group = bot["members"] != nil
        let key = bot.text("avatar", "codaAvatar")
        if group { avatar.image = icon("person.2.fill") }
        else {
            avatar.image = portraits?.image(key) { [weak self] image in self?.avatar.image = image }
                ?? roleImage(key) ?? ClientProduct.bot.logo
        }
        avatar.contentMode = group ? .scaleAspectFit : .scaleAspectFill
        avatar.tintColor = .secondaryLabel
        avatar.backgroundColor = .secondarySystemBackground
        avatar.layer.cornerRadius = 42
        avatar.clipsToBounds = true
        avatar.isAccessibilityElement = false
        name.font = .preferredFont(forTextStyle: .title1)
        name.textColor = .label
        name.text = bot.text("name", "Coda")
        name.accessibilityTraits.insert(.header)
        greeting.textColor = .secondaryLabel
        greeting.font = .preferredFont(forTextStyle: .body)
        let intro = bot.object("intro")
        greeting.text = intro.text("greeting").nilIfEmpty
        greeting.isHidden = greeting.text == nil
        for label in [name, greeting] {
            label.adjustsFontForContentSizeCategory = true
            label.textAlignment = .center
            label.numberOfLines = 0
        }
        suggestions.axis = .vertical
        suggestions.spacing = 8
        let prompts = (intro["suggestions"] as? [String] ?? []).map(\.trimmed).filter { !$0.isEmpty }
        for text in prompts {
            var config = UIButton.Configuration.glass()
            config.title = text
            config.titleLineBreakMode = .byWordWrapping
            config.baseForegroundColor = .label
            config.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { input in
                var output = input
                output.font = UIFont.preferredFont(forTextStyle: .subheadline)
                return output
            }
            config.image = icon("arrow.down.left")?.applyingSymbolConfiguration(.init(pointSize: 12, weight: .medium))
            config.imagePlacement = .trailing
            config.imagePadding = 10
            config.contentInsets = .init(top: 11, leading: 16, bottom: 11, trailing: 16)
            config.cornerStyle = .fixed
            config.background.cornerRadius = 22
            let button = UIButton(configuration: config)
            button.addAction(UIAction { _ in compose(text) }, for: .touchUpInside)
            button.accessibilityLabel = text
            button.accessibilityHint = "填入草稿，可以修改后再发送"
            button.titleLabel?.adjustsFontForContentSizeCategory = true
            button.titleLabel?.numberOfLines = 0
            button.setContentCompressionResistancePriority(.required, for: .vertical)
            let minimum = button.heightAnchor.constraint(greaterThanOrEqualToConstant: 44)
            minimum.priority = UILayoutPriority(999)
            minimum.isActive = true
            suggestions.addArrangedSubview(button)
        }
        content.axis = .vertical
        content.alignment = .center
        content.spacing = 8
        [avatar, name, greeting, suggestions].forEach(content.addArrangedSubview)
        content.setCustomSpacing(14, after: avatar)
        content.setCustomSpacing(22, after: greeting)
        contentInsetAdjustmentBehavior = .never
        keyboardDismissMode = .interactive
        alwaysBounceVertical = false
        suggestions.isHidden = suggestions.arrangedSubviews.isEmpty
        content.translatesAutoresizingMaskIntoConstraints = false
        addSubview(content)
        // 正常高度居中。分屏、键盘和辅助字号下完整保留正文及所有入口。
        let viewport = frameLayoutGuide, layout = contentLayoutGuide
        let width = content.widthAnchor.constraint(equalTo: viewport.widthAnchor, multiplier: 0.86)
        width.priority = UILayoutPriority(999)
        let fit = layout.heightAnchor.constraint(equalTo: viewport.heightAnchor)
        fit.priority = .defaultLow
        NSLayoutConstraint.activate([
            layout.widthAnchor.constraint(equalTo: viewport.widthAnchor),
            layout.heightAnchor.constraint(greaterThanOrEqualTo: viewport.heightAnchor), fit,
            content.topAnchor.constraint(greaterThanOrEqualTo: layout.topAnchor, constant: 20),
            content.bottomAnchor.constraint(lessThanOrEqualTo: layout.bottomAnchor, constant: -24),
            content.centerXAnchor.constraint(equalTo: layout.centerXAnchor),
            content.centerYAnchor.constraint(equalTo: layout.centerYAnchor, constant: -4),
            content.widthAnchor.constraint(lessThanOrEqualToConstant: 390), width,
            suggestions.widthAnchor.constraint(equalTo: content.widthAnchor),
            greeting.widthAnchor.constraint(equalTo: content.widthAnchor),
            name.widthAnchor.constraint(lessThanOrEqualTo: content.widthAnchor),
            avatar.widthAnchor.constraint(equalToConstant: 84), avatar.heightAnchor.constraint(equalToConstant: 84)
        ])
    }

    required init?(coder: NSCoder) { nil }

}
