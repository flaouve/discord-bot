use chrono::{DateTime, TimeZone, Utc};
use kekse_bot::bot::ChannelMessageInfo;
use kekse_bot::rules::parser::{combine_channel_messages, parse_rules, MAX_RULE_TEXT_CHARS};

fn msg(id: &str, content: &str, ts: DateTime<Utc>) -> ChannelMessageInfo {
    ChannelMessageInfo {
        id: id.to_string(),
        channel_id: "100".to_string(),
        author_id: "200".to_string(),
        author_username: "admin".to_string(),
        content: content.to_string(),
        timestamp: ts,
        ..Default::default()
    }
}

#[test]
fn combine_channel_messages_sorts_chronologically_with_snowflake_tiebreak_and_skips_blank() {
    let t1 = Utc.with_ymd_and_hms(2026, 1, 1, 10, 0, 0).unwrap();
    let t2 = Utc.with_ymd_and_hms(2026, 1, 1, 11, 0, 0).unwrap();

    let messages = vec![
        msg("30", "third", t2),
        msg("20", "   \n  ", t1),
        msg("12", "second", t1),
        msg("2", "first", t1),
        msg("40", "", t2),
    ];

    let combined = combine_channel_messages(&messages);
    assert_eq!(combined, "first\n\nsecond\n\nthird");
}

#[test]
fn user_example_1_standard_numbered_with_nested_subbullets_and_subtext_footer() {
    let raw = r#"# Server Rules
Welcome! Please read carefully.

1. **Respect:** Treat everyone with respect.
2. **No spam:** Do not flood channels or spam pings.
3. **No NSFW:** Keep all channels SFW at all times.
4. **Stay on topic:** Use the appropriate channel for each topic.
5. **No self-promo:** Advertising without permission is forbidden.
6. **English & Turkish:** Please keep chats understandable.
7. **No raids:** Do not organize or participate in raids.
8. **Privacy:** Never share personal information.
9. **Listen to staff:** Follow moderator instructions.
10. **Platform rules:** You must follow Discord's rules:
    - Terms of Service: https://discord.com/terms
    - Community Guidelines: https://discord.com/guidelines

---
-# Rules are subject to change at any time.
-# Last updated: 2026"#;

    let rules = parse_rules(raw);
    assert_eq!(rules.len(), 10, "expected 10 rules, got: {rules:#?}");
    assert!(rules[0].starts_with("**Respect:** Treat everyone"));
    assert!(rules[9].starts_with("**Platform rules:**"));
    assert!(
        rules[9].contains("Terms of Service"),
        "rule 10 should include ToS sub-bullet: {}",
        rules[9]
    );
    assert!(
        rules[9].contains("Community Guidelines"),
        "rule 10 should include Community Guidelines sub-bullet: {}",
        rules[9]
    );
    assert!(
        rules.iter().all(|r| !r.contains("subject to change")),
        "subtext footer should be excluded: {rules:#?}"
    );
    assert!(
        rules.iter().all(|r| !r.contains("Last updated")),
        "subtext footer should be excluded: {rules:#?}"
    );
    assert!(
        rules.iter().all(|r| !r.contains("---")),
        "horizontal rule should be excluded: {rules:#?}"
    );
}

#[test]
fn user_example_2_bold_wrapped_numbered_rules_with_extended_details_and_secondary_section() {
    let raw = r#"# Community Rules
**1. Be compassionate.**All kinds of harassment, hate speech, and bullying are strictly prohibited.
**2. Keep it safe.**No NSFW, gore, or disturbing media anywhere on the server.
**3. No spamming.**Avoid flooding text, emojis, stickers, or voice channels.
**4. Respect privacy.**Do not dox or share personal details without consent.
**5. Use right channels.**Post memes, bots, and support questions in their dedicated channels.
**6. No unsolicited ads.**Self-promotion and DM advertising are not allowed.
**7. Severe violations.**Certain severe offenses carry immediate escalation (see below).
**8. No impersonation.**Do not pretend to be staff or other members.
**9. Safe links only.**No phishing, IP loggers, or malware links.
**10. English main chat.**Use English in general channels so everyone can participate.
**11. Fair voice usage.**No soundboards or ear-rape mics in public voice channels.
**12. Follow Discord ToS.**All Discord Terms of Service and Guidelines apply.
**13. Moderators have final verdict.**Staff decisions are final; appeal via ticket if needed.

## 📣 Extended details on Rule 7. below:
- **Tier 1:** Minor disruption or repeated warnings.
- **Tier 2:** Hate speech, severe harassment, or evasion.
- **Tier 3:** Illegal content, doxxing, or raids.

**## Community Guidelines 📑 **
- **Be helpful:** Assist newcomers when you can.
- **Stay constructive:** Keep feedback respectful and actionable."#;

    let rules = parse_rules(raw);
    assert_eq!(rules.len(), 13, "expected 13 rules, got: {rules:#?}");
    assert_eq!(
        rules[0],
        "**Be compassionate.** All kinds of harassment, hate speech, and bullying are strictly prohibited."
    );
    assert_eq!(
        rules[12],
        "**Moderators have final verdict.** Staff decisions are final; appeal via ticket if needed."
    );
    assert!(rules.iter().all(|r| !r.contains("Tier 1")));
    assert!(rules.iter().all(|r| !r.contains("Tier 2")));
    assert!(rules.iter().all(|r| !r.contains("Tier 3")));
    assert!(rules.iter().all(|r| !r.contains("Be helpful")));
    assert!(rules.iter().all(|r| !r.contains("Stay constructive")));
}

#[test]
fn user_example_3_aderion_bilingual_blockquoted_unicode_bullets() {
    let raw = concat!(
        "> ## Aderion Discord Sunucu Kuralları\n",
        "> ・ Saygılı olun, küfür ve hakaret yasaktır.\n",
        "> ・ Reklam ve izinsiz tanıtım yasaktır.\n",
        "> ・ Spam ve flood yapmayın.\n",
        "> ・ NSFW içerik paylaşmayın.\n",
        "> ・ Kişisel bilgileri paylaşmayın.\n",
        "> ・ Siyasi ve dini tartışma yapmayın.\n",
        "> ・ Doğru kanalları kullanın.\n",
        "> ・ Ses kanallarında rahatsızlık vermeyin.\n",
        "> ・ Yetkililerin uyarılarına uyun.\n",
        "> ・ Discord ToS kurallarına uyun.\n",
        "> ・ Irkçılık ve ayrımcılık yasaktır.\n",
        "> ・ Troll ve kışkırtma yasaktır.\n",
        "> ・ Bot komutlarını ilgili kanalda kullanın.\n",
        "> ・ Sahte hesap ve alt hesap yasaktır.\n",
        "> ・ Başkalarını taklit etmeyin.\n",
        "> ・ Zararlı bağlantı paylaşmayın.\n",
        "> ・ Özel mesajdan rahatsızlık vermeyin.\n",
        "> ・ Ticaret ve dolandırıcılık yasaktır.\n",
        "> ・ Telif hakkı ihlali yapan içerik paylaşmayın.\n",
        "> ・ Etiket spamı yapmayın.\n",
        "> ・ Gizli odaları suistimal etmeyin.\n",
        "> ・ Sunucu düzenini bozmayın.\n",
        "> ・ Şikayetlerinizi ticket üzerinden iletin.\n",
        "> ・ Yönetim kararlarına saygı duyun.\n",
        "> ## Önemli\n",
        "> Kurallara uymayanlar cezalandırılır.\n",
        "> ### Aderion Yönetim Ekibi> ## Aderion Discord Server Rules\n",
        "> ・ Be respectful, profanity and insults are prohibited.> ・ Mocking or harassing members is prohibited.\n",
        "> ・ No advertising or self-promotion.\n",
        "> ・ No spam or flood.\n",
        "> ・ No NSFW content.\n",
        "> ・ Do not share personal info.\n",
        "> ・ No political or religious debates.\n",
        "> ・ Use the right channels.\n",
        "> ・ Do not disturb voice channels.\n",
        "> ・ Follow staff warnings.\n",
        "> ・ Follow Discord ToS.\n",
        "> ・ No racism or discrimination.\n",
        "> ・ No trolling or provocation.\n",
        "> ・ Use bot commands in the proper channel.\n",
        "> ・ No alt accounts.\n",
        "> ・ Do not impersonate others.\n",
        "> ・ No malicious links.\n",
        "> ・ Do not harass in DMs.\n",
        "> ・ No trading or scams.\n",
        "> ・ No pirated content.\n",
        "> ・ No ping spam.\n",
        "> ・ Do not abuse private rooms.\n",
        "> ・ Do not disrupt server order.\n",
        "> ・ Submit complaints via ticket.\n",
        "> ・ Respect management decisions.\n",
        "> ## Important\n",
        "> Those who violate the rules will be punished.\n",
        "> ### Aderion Management Team\n"
    );

    let rules = parse_rules(raw);
    assert_eq!(rules.len(), 24, "expected 24 TR rules, got: {rules:#?}");
    assert_eq!(rules[0], "Saygılı olun, küfür ve hakaret yasaktır.");
    assert_eq!(rules[23], "Yönetim kararlarına saygı duyun.");
    assert!(rules.iter().all(|r| !r.contains("Önemli")));
    assert!(rules.iter().all(|r| !r.contains("cezalandırılır")));
    assert!(rules.iter().all(|r| !r.contains("Yönetim Ekibi")));
    assert!(rules.iter().all(|r| !r.contains("Be respectful")));
    assert!(rules.iter().all(|r| !r.contains("Mocking")));
}

#[test]
fn user_example_3_glued_blockquote_bullet_splits_cleanly() {
    let raw = concat!(
        "> ## Server Rules\n",
        "> ・ First rule is prohibited.> ・ Mocking others is prohibited.\n",
        "> ・ Third rule stays clean.\n",
        "> ## Important\n",
        "> Staff may update these rules.\n"
    );

    let rules = parse_rules(raw);
    assert_eq!(
        rules,
        vec![
            "First rule is prohibited.",
            "Mocking others is prohibited.",
            "Third rule stays clean.",
        ]
    );
}

#[test]
fn user_example_4_bold_number_dot_outside_with_intro_bullet_and_nested_subbullets() {
    let raw = r#"# SCP:SL Server Rules
- To make things easier, please read the numbered rules below before playing.

**1**. Be respectful to all players and staff.
**2**. Do not post NSFW or shocking content.
- This includes using spoilers to hide offensive images.
- Jokes about self-harm are strictly forbidden.
**3**. No spamming in text or voice channels.
**4**. Do not advertise other servers without approval.
**5**. Follow all Discord Terms of Service.
**6**. Keep politics and religion out of main chat.
**7**. No cheating, exploiting, or teaming unfairly.
**8**. Respect voice channel etiquette and avoid mic spam.
**9**. Do not impersonate staff members.
**10**. Use the ticket channel for reports and appeals.
**11**. Staff reserve the right to act on situations not explicitly listed."#;

    let rules = parse_rules(raw);
    assert_eq!(rules.len(), 11, "expected 11 rules, got: {rules:#?}");
    assert_eq!(rules[0], "Be respectful to all players and staff.");
    assert!(
        rules[1].contains("Do not post NSFW or shocking content."),
        "rule 2 title missing: {}",
        rules[1]
    );
    assert!(
        rules[1].contains("spoilers"),
        "rule 2 should fold nested spoiler bullet: {}",
        rules[1]
    );
    assert!(
        rules[1].contains("self-harm"),
        "rule 2 should fold second nested bullet: {}",
        rules[1]
    );
    assert!(
        rules.iter().all(|r| !r.contains("To make things easier")),
        "intro bullet should be ignored: {rules:#?}"
    );
    assert!(rules[10].starts_with("Staff reserve the right"));
}

#[test]
fn internet_format_keycap_emoji_headings() {
    let raw = r#"# Server Rules
### 1️⃣ Be Respectful
Treat all members with respect and kindness.

### 2️⃣ No Spam
Do not spam messages, emojis, or pings.

### 3️⃣ Stay Safe
Never share personal or sensitive information.

### 4️⃣ Keep It Clean
No NSFW, gore, or hate speech allowed.

### 5️⃣ Listen to Staff
Follow moderator instructions promptly."#;

    let rules = parse_rules(raw);
    assert_eq!(rules.len(), 5, "expected 5 rules, got: {rules:#?}");
    assert_eq!(
        rules[0],
        "Be Respectful\nTreat all members with respect and kindness."
    );
    assert_eq!(
        rules[4],
        "Listen to Staff\nFollow moderator instructions promptly."
    );
}

#[test]
fn internet_format_rule_kural_regel_and_paren_numbers() {
    let raw = r#"Rule 1: Be polite to everyone.
Rule #2 - No spamming or flooding.
Kural 3: Reklam yapmak yasaktır.
Regel 4: Kein NSFW-Inhalt erlaubt.
5) Follow Discord Terms of Service."#;

    let rules = parse_rules(raw);
    assert_eq!(
        rules,
        vec![
            "Be polite to everyone.",
            "No spamming or flooding.",
            "Reklam yapmak yasaktır.",
            "Kein NSFW-Inhalt erlaubt.",
            "Follow Discord Terms of Service.",
        ]
    );
}

#[test]
fn internet_format_numbered_markdown_headings() {
    let raw = r#"### 1. Be Respectful
Treat everyone fairly.

### 2. No Advertising
Ask staff before posting links."#;

    let rules = parse_rules(raw);
    assert_eq!(
        rules,
        vec![
            "Be Respectful\nTreat everyone fairly.",
            "No Advertising\nAsk staff before posting links.",
        ]
    );
}

#[test]
fn internet_format_simple_bullet_list() {
    let raw = r#"## Rules
• **Be kind:** Treat everyone nicely.
- **No spam:** Keep chat readable.
* **Stay on topic:** Use the right channel."#;

    let rules = parse_rules(raw);
    assert_eq!(
        rules,
        vec![
            "**Be kind:** Treat everyone nicely.",
            "**No spam:** Keep chat readable.",
            "**Stay on topic:** Use the right channel.",
        ]
    );
}

#[test]
fn empty_whitespace_headers_and_footer_only_return_empty() {
    assert!(parse_rules("").is_empty());
    assert!(parse_rules("   \n\t\n  ").is_empty());
    assert!(parse_rules("# Server Rules\n## Welcome\n---\n-# Updated today").is_empty());
    assert!(parse_rules("## Important\nPlease obey the law.\n### Staff Team").is_empty());
}

#[test]
fn long_rule_is_truncated_to_max_rule_text_chars() {
    let long_body = "a".repeat(MAX_RULE_TEXT_CHARS + 250);
    let raw = format!("1. {long_body}");

    let rules = parse_rules(&raw);
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].chars().count(), MAX_RULE_TEXT_CHARS);
    assert!(rules[0].ends_with("..."));
}

#[test]
fn multi_section_numbered_rules_keep_all_sections() {
    let raw = r#"## General Rules
1. Be respectful.
2. No spam.
3. No NSFW.

## Voice Rules
4. Use push-to-talk if noisy.
5. No soundboards."#;

    let rules = parse_rules(raw);
    assert_eq!(
        rules,
        vec![
            "Be respectful.",
            "No spam.",
            "No NSFW.",
            "Use push-to-talk if noisy.",
            "No soundboards.",
        ]
    );
}

#[test]
fn heading_with_do_not_and_info_does_not_skip_bullet_rules() {
    let raw = r#"## Do not break these rules
- Be kind
- No spam"#;

    let rules = parse_rules(raw);
    assert_eq!(rules, vec!["Be kind", "No spam"]);

    let info_heading = r#"## Server Info and Guidelines
- Stay polite
- Keep it clean"#;
    assert_eq!(
        parse_rules(info_heading),
        vec!["Stay polite", "Keep it clean"]
    );

    let turkish_important = r#"## Rules
- Be nice
## İMPORTANT
- Violations lead to a ban"#;
    assert_eq!(parse_rules(turkish_important), vec!["Be nice"]);
}
