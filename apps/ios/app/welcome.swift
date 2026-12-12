import UIKit

/// 复用角色自己的开场白。没有开场白的角色只显示头像和名称。
final class Welcome: UIView {
    init(bot: Record, portraits: BotPortraits?) {
        super.init(frame: .zero)
        let group = bot["members"] != nil
        let key = bot.text("avatar", "codaAvatar")
        let avatar = UIImageView()
        if group { avatar.image = icon("person.2.fill") }
        else {
            avatar.image = portraits?.image(key) { [weak avatar] image in avatar?.image = image }
                ?? roleImage(key) ?? ClientProduct.bot.logo
        }
        avatar.contentMode = group ? .scaleAspectFit : .scaleAspectFill
        avatar.tintColor = .secondaryLabel
        avatar.backgroundColor = .secondarySystemBackground
        avatar.layer.cornerRadius = 46
        avatar.clipsToBounds = true
        let name = UILabel()
        name.font = .preferredFont(forTextStyle: .title1)
        name.textColor = .label
        name.text = bot.text("name", "Coda")
        let greeting = UILabel()
        greeting.textColor = .secondaryLabel
        greeting.font = .preferredFont(forTextStyle: .body)
        greeting.text = bot.object("intro").text("greeting").nilIfEmpty
        greeting.isHidden = greeting.text == nil
        for label in [name, greeting] {
            label.adjustsFontForContentSizeCategory = true
            label.textAlignment = .center
            label.numberOfLines = 0
        }
        let content = UIStackView(arrangedSubviews: [avatar, name, greeting])
        content.axis = .vertical
        content.spacing = 10
        content.setCustomSpacing(18, after: avatar)
        content.alignment = .center
        content.translatesAutoresizingMaskIntoConstraints = false
        addSubview(content)
        let width = content.widthAnchor.constraint(equalTo: widthAnchor, multiplier: 0.80)
        width.priority = .defaultHigh
        NSLayoutConstraint.activate([
            content.centerXAnchor.constraint(equalTo: centerXAnchor),
            content.centerYAnchor.constraint(equalTo: centerYAnchor, constant: -14),
            content.widthAnchor.constraint(lessThanOrEqualToConstant: 390), width,
            avatar.widthAnchor.constraint(equalToConstant: 92), avatar.heightAnchor.constraint(equalToConstant: 92)
        ])
        clipsToBounds = true
        isUserInteractionEnabled = false
    }

    required init?(coder: NSCoder) { nil }
    override func layoutSubviews() {
        super.layoutSubviews()
        subviews.first?.isHidden = bounds.height < 270
    }
}
