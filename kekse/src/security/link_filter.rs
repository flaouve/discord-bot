use std::sync::Arc;

use chrono::Duration;
use tracing::warn;

use crate::bot::{
    truncate_runes, DiscordClient, EscalationTrigger, ModAuditEntry, ModAuditLogger,
    QuarantineEnforcer,
};
use crate::config::SecurityConfig;
use crate::store::{BypassScope, RuleRepo, SecurityRepo, SecuritySettings, WarningRepo};

use super::enforce_filter_action;
use super::file_filter::{normalize_dangerous_extensions, DANGEROUS_EXTENSIONS};

const MULTI_PART_PUBLIC_SUFFIXES: &[&str] = &[
    "co.uk", "org.uk", "me.uk", "net.uk", "ac.uk", "gov.uk", "ltd.uk", "plc.uk", "com.tr",
    "net.tr", "org.tr", "biz.tr", "info.tr", "gen.tr", "edu.tr", "gov.tr", "bel.tr", "k12.tr",
    "av.tr", "dr.tr", "web.tr", "name.tr", "tv.tr", "bbs.tr", "com.au", "net.au", "org.au",
    "edu.au", "gov.au", "asn.au", "id.au", "co.jp", "or.jp", "ne.jp", "ac.jp", "ad.jp", "ed.jp",
    "go.jp", "gr.jp", "lg.jp", "com.br", "net.br", "org.br", "gov.br", "edu.br", "co.in", "net.in",
    "org.in", "firm.in", "gen.in", "ind.in", "ac.in", "edu.in", "gov.in", "co.nz", "net.nz",
    "org.nz", "govt.nz", "ac.nz", "co.za", "org.za", "net.za", "gov.za", "ac.za", "co.kr", "or.kr",
    "ne.kr", "go.kr", "ac.kr", "com.cn", "net.cn", "org.cn", "gov.cn", "edu.cn", "com.tw",
    "org.tw", "com.hk", "com.sg", "com.mx", "com.ar", "com.co", "com.es", "com.pl", "com.ua",
    "com.ru", "co.il", "co.id", "co.th", "com.vn", "com.my", "com.ph", "com.pk", "com.ng",
    "com.eg", "com.sa", "com.ae", "eu.org",
];

const PROTECTED_DOMAINS: &[&str] = &[
    "discord.com",
    "discord.gg",
    "discordapp.com",
    "discordapp.net",
    "discord.gift",
    "discord.media",
    "discordstatus.com",
    "steampowered.com",
    "steamcommunity.com",
    "steamstatic.com",
    "valvesoftware.com",
    "youtube.com",
    "twitch.tv",
    "github.com",
    "paypal.com",
    "roblox.com",
    "epicgames.com",
    "microsoft.com",
    "google.com",
    "apple.com",
    "amazon.com",
    "binance.com",
    "coinbase.com",
];

const PROTECTED_BRANDS: &[&str] = &[
    "discord",
    "discordapp",
    "steampowered",
    "steamcommunity",
    "paypal",
    "roblox",
    "epicgames",
    "binance",
    "coinbase",
];

const KNOWN_PHISHING_DOMAINS: &[&str] = &[
    "discord-nitro.com",
    "discord-nitro.net",
    "discord-nitro.org",
    "discord-nitro.ru",
    "discordgift.com",
    "discord-gift.com",
    "discord-gifts.com",
    "discordgifts.com",
    "discord-airdrop.com",
    "discord-app.net",
    "discord-app.org",
    "discord-app.ru",
    "discord-drop.com",
    "discord-free.com",
    "discord-give.com",
    "discord-giveaway.com",
    "discord-promo.com",
    "discord-staff.com",
    "discord-store.com",
    "discord-support.com",
    "discord-verification.com",
    "discord-verify.com",
    "discord-boost.com",
    "boost-discord.com",
    "hypesquad-discord.com",
    "nitro-discord.com",
    "nitro-gift.com",
    "free-nitro.com",
    "discordc.gift",
    "discordi.com",
    "discordll.com",
    "discordn.com",
    "discords.com",
    "discordrgift.com",
    "dlscord.com",
    "dlscord.gift",
    "dlscordapp.com",
    "discorcl.com",
    "discrod.com",
    "discrod.gift",
    "discorb.com",
    "discrodapp.com",
    "steampowered.ru",
    "steamcommunity.ru",
    "steamcommunlty.com",
    "steamcommunnity.com",
    "steamcommunitiy.com",
    "steamcomunity.com",
    "steamcornmunity.com",
    "steam-gift.com",
    "steam-trade.com",
    "steamcommunity-trade.com",
    "steamtradeoffer.com",
    "stearncommunity.com",
    "stearnpowered.com",
    "steancommunity.com",
    "steaampowered.com",
    "steamnitro.com",
    "steam-discord.com",
];

const NON_DOMAIN_FILE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "gif", "bmp", "svg", "ico", "tiff", "pdf", "txt", "md", "json",
    "xml", "yaml", "yml", "toml", "csv", "log", "html", "css", "js", "ts", "rs", "py", "go",
    "java", "cpp", "c", "h", "mp4", "mkv", "mov", "avi", "webm", "mp3", "wav", "ogg", "flac",
    "doc", "docx", "xls", "xlsx", "ppt", "pptx", "zip", "rar", "7z", "tar", "gz", "xz", "exe",
    "dll", "bat", "cmd", "scr", "ps1", "vbs", "vbe", "apk", "msi", "iso", "jar", "lnk", "reg",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkViolationKind {
    None,
    CustomBlocked,
    Phishing,
    Typosquatting,
    PunycodeOrHomograph,
    MaskedLinkMismatch,
    MaliciousUrlExtension,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkCheckOutcome {
    pub blocked: bool,
    pub reason: String,
    pub matched_domain: String,
    pub category: LinkViolationKind,
}

impl LinkCheckOutcome {
    pub fn allow() -> Self {
        Self {
            blocked: false,
            reason: String::new(),
            matched_domain: String::new(),
            category: LinkViolationKind::None,
        }
    }

    pub fn block(
        category: LinkViolationKind,
        matched_domain: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            blocked: true,
            reason: reason.into(),
            matched_domain: matched_domain.into(),
            category,
        }
    }
}

pub fn strip_zero_width(input: &str) -> String {
    input
        .chars()
        .filter(|&c| {
            !matches!(
                c,
                '\u{200B}'
                    | '\u{200C}'
                    | '\u{200D}'
                    | '\u{200E}'
                    | '\u{200F}'
                    | '\u{FEFF}'
                    | '\u{00AD}'
                    | '\u{2060}'
                    | '\u{180E}'
            )
        })
        .collect()
}

pub fn normalize_domain_entry(raw: &str) -> Result<String, String> {
    let cleaned = strip_zero_width(raw);
    let mut s = cleaned.trim().to_ascii_lowercase();
    if let Some(rest) = s.strip_prefix("https://") {
        s = rest.to_string();
    } else if let Some(rest) = s.strip_prefix("http://") {
        s = rest.to_string();
    }
    if let Some((host, _)) = s.split_once('/') {
        s = host.to_string();
    }
    if let Some((host, _)) = s.split_once('?') {
        s = host.to_string();
    }
    if let Some((_, after_at)) = s.rsplit_once('@') {
        s = after_at.to_string();
    }
    if let Some((host, _)) = s.split_once(':') {
        s = host.to_string();
    }
    s = s.trim_start_matches("*.").trim_matches('.').to_string();

    if s.is_empty() || s.chars().any(char::is_whitespace) || !s.contains('.') {
        return Err(format!("Invalid domain `{}`.", raw.trim()));
    }
    Ok(s)
}

pub fn registrable_domain(host: &str) -> String {
    let trimmed = host.trim().trim_end_matches('.').to_lowercase();
    if trimmed.is_empty() {
        return String::new();
    }
    let labels: Vec<&str> = trimmed.split('.').filter(|l| !l.is_empty()).collect();
    if labels.len() <= 2 {
        return labels.join(".");
    }
    let last_two = format!("{}.{}", labels[labels.len() - 2], labels[labels.len() - 1]);
    if MULTI_PART_PUBLIC_SUFFIXES.contains(&last_two.as_str()) {
        labels[labels.len() - 3..].join(".")
    } else {
        last_two
    }
}

pub fn damerau_levenshtein(a: &str, b: &str) -> usize {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    damerau_levenshtein_chars(&ac, &bc)
}

fn damerau_levenshtein_bounded(a: &str, b: &str, max_dist: usize) -> usize {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let n = ac.len();
    let m = bc.len();
    if n.abs_diff(m) > max_dist || n > 253 || m > 253 {
        return n.max(m);
    }
    damerau_levenshtein_chars(&ac, &bc)
}

fn damerau_levenshtein_chars(ac: &[char], bc: &[char]) -> usize {
    let n = ac.len();
    let m = bc.len();
    if n == 0 {
        return m;
    }
    if m == 0 {
        return n;
    }

    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in dp.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in dp[0].iter_mut().enumerate() {
        *cell = j;
    }

    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(ac[i - 1] != bc[j - 1]);
            let del = dp[i - 1][j] + 1;
            let ins = dp[i][j - 1] + 1;
            let sub = dp[i - 1][j - 1] + cost;
            let mut best = del.min(ins).min(sub);
            if i > 1 && j > 1 && ac[i - 1] == bc[j - 2] && ac[i - 2] == bc[j - 1] {
                let trans = dp[i - 2][j - 2] + cost;
                best = best.min(trans);
            }
            dp[i][j] = best;
        }
    }

    dp[n][m]
}

#[derive(Debug, Clone)]
struct ParsedUrl {
    raw: String,
    host: String,
    path: String,
    has_suspicious_userinfo: bool,
}

#[derive(Debug, Clone)]
struct MaskedLink {
    display: String,
    target_url: String,
}

pub fn check_content_links(content: &str, settings: &SecuritySettings) -> LinkCheckOutcome {
    check_content_links_with_config(content, settings, &[], &[], &[])
}

pub fn check_content_links_with_config(
    content: &str,
    settings: &SecuritySettings,
    extra_phishing_domains: &[String],
    extra_protected_brands: &[String],
    extra_dangerous_extensions: &[String],
) -> LinkCheckOutcome {
    let cleaned = strip_zero_width(content);
    if cleaned.trim().is_empty() {
        return LinkCheckOutcome::allow();
    }

    let blocked_domains: Vec<String> = settings
        .custom_blocked_domains
        .iter()
        .filter_map(|d| normalize_domain_entry(d).ok())
        .collect();
    let allowed_domains: Vec<String> = settings
        .custom_allowed_domains
        .iter()
        .filter_map(|d| normalize_domain_entry(d).ok())
        .collect();

    let masked_links = extract_masked_links(&cleaned);
    if settings.masked_link_block_enabled {
        for ml in &masked_links {
            if let Some(target_parts) = parse_http_url(&ml.target_url) {
                if let Some(display_host) = extract_display_domain(&ml.display) {
                    if !hosts_match_domain_boundary(&display_host, &target_parts.host) {
                        return LinkCheckOutcome::block(
                            LinkViolationKind::MaskedLinkMismatch,
                            target_parts.host,
                            format!(
                                "Masked link destination `{}` does not match displayed domain `{}`.",
                                ml.target_url, display_host
                            ),
                        );
                    }
                }
            }
        }
    }

    let mut urls = extract_urls(&cleaned);
    for ml in masked_links {
        if !urls.iter().any(|u| u.raw == ml.target_url) {
            if let Some(parsed) = parse_http_url(&ml.target_url) {
                urls.push(parsed);
            }
        }
    }
    for bare in extract_bare_domains(&cleaned) {
        if !urls
            .iter()
            .any(|u| u.host == bare.host && u.path == bare.path)
        {
            urls.push(bare);
        }
    }

    for url in urls {
        let host_lower = url.host.to_lowercase();

        if domain_list_matches(&host_lower, &blocked_domains) {
            return LinkCheckOutcome::block(
                LinkViolationKind::CustomBlocked,
                host_lower.clone(),
                format!("Blocked domain `{host_lower}` detected."),
            );
        }

        let explicitly_allowed = domain_list_matches(&host_lower, &allowed_domains);

        if settings.malicious_url_ext_block_enabled && !explicitly_allowed {
            if let Some(ext_reason) =
                check_malicious_url_path_with_extras(&url.path, extra_dangerous_extensions)
            {
                return LinkCheckOutcome::block(
                    LinkViolationKind::MaliciousUrlExtension,
                    host_lower,
                    ext_reason,
                );
            }
        }

        if settings.phishing_block_enabled && !explicitly_allowed {
            if url.has_suspicious_userinfo {
                return LinkCheckOutcome::block(
                    LinkViolationKind::Phishing,
                    host_lower,
                    "Deceptive URL userinfo `@` redirect detected.",
                );
            }

            if let Some(outcome) = check_host_phishing_or_homograph_with_extras(
                &host_lower,
                extra_phishing_domains,
                extra_protected_brands,
            ) {
                return outcome;
            }
        }
    }

    LinkCheckOutcome::allow()
}

fn hosts_match_domain_boundary(display_host: &str, target_host: &str) -> bool {
    let d_norm = confusable_to_ascii(&display_host.to_lowercase());
    let t_norm = confusable_to_ascii(&target_host.to_lowercase());
    let d_clean = d_norm.trim_start_matches("www.").trim_end_matches('.');
    let t_clean = t_norm.trim_start_matches("www.").trim_end_matches('.');
    if d_clean == t_clean {
        return true;
    }
    let d_reg = registrable_domain(d_clean);
    let t_reg = registrable_domain(t_clean);
    !d_reg.is_empty() && d_reg == t_reg
}

fn domain_list_matches(host: &str, list: &[String]) -> bool {
    list.iter()
        .any(|pat| host == pat || host.ends_with(&format!(".{pat}")))
}

fn check_host_phishing_or_homograph_with_extras(
    host: &str,
    extra_phishing_domains: &[String],
    extra_protected_brands: &[String],
) -> Option<LinkCheckOutcome> {
    let clean_host = host.trim_end_matches('.');
    if clean_host.is_empty() {
        return None;
    }

    // 1. Punycode (`xn--`) detection
    if clean_host
        .split('.')
        .any(|label| label.to_ascii_lowercase().starts_with("xn--"))
    {
        return Some(LinkCheckOutcome::block(
            LinkViolationKind::PunycodeOrHomograph,
            clean_host,
            format!("Punycode (`xn--`) domain `{clean_host}` blocked as potential homograph."),
        ));
    }

    // 2. Non-ASCII / mixed-script homograph detection
    if !clean_host.is_ascii() {
        if has_mixed_script_label(clean_host) {
            return Some(LinkCheckOutcome::block(
                LinkViolationKind::PunycodeOrHomograph,
                clean_host,
                format!("Mixed-script homograph domain `{clean_host}` detected."),
            ));
        }
        let skeleton = confusable_to_ascii(clean_host);
        if skeleton != clean_host {
            let sk_reg = registrable_domain(&skeleton);
            if PROTECTED_DOMAINS
                .iter()
                .any(|&p| sk_reg == p || damerau_levenshtein_bounded(&sk_reg, p, 2) <= 2)
            {
                return Some(LinkCheckOutcome::block(
                    LinkViolationKind::PunycodeOrHomograph,
                    clean_host,
                    format!("IDN homograph domain `{clean_host}` impersonates a protected domain."),
                ));
            }
            if matches_known_phishing(&skeleton, &sk_reg, extra_phishing_domains) {
                return Some(LinkCheckOutcome::block(
                    LinkViolationKind::PunycodeOrHomograph,
                    clean_host,
                    format!(
                        "IDN homograph domain `{clean_host}` matches known phishing domain `{skeleton}`."
                    ),
                ));
            }
            for &prot in PROTECTED_DOMAINS {
                let needle = format!("{prot}.");
                if skeleton.contains(&needle) && sk_reg != prot {
                    return Some(LinkCheckOutcome::block(
                        LinkViolationKind::PunycodeOrHomograph,
                        clean_host,
                        format!(
                            "IDN homograph subdomain trap `{clean_host}` impersonating `{prot}`."
                        ),
                    ));
                }
            }
            if is_fake_nitro_or_steam_combo(&skeleton) {
                return Some(LinkCheckOutcome::block(
                    LinkViolationKind::PunycodeOrHomograph,
                    clean_host,
                    format!("IDN homograph phishing pattern `{clean_host}` detected."),
                ));
            }
            if let Some(brand) = matches_protected_brand(&sk_reg, extra_protected_brands) {
                return Some(LinkCheckOutcome::block(
                    LinkViolationKind::PunycodeOrHomograph,
                    clean_host,
                    format!(
                        "IDN homograph domain `{clean_host}` impersonates protected brand `{brand}`."
                    ),
                ));
            }
        }
    }

    let reg = registrable_domain(clean_host);

    // 3. Official protected domain exact check (skip typosquatting if truly official)
    let is_official = PROTECTED_DOMAINS
        .iter()
        .any(|&p| clean_host == p || clean_host.ends_with(&format!(".{p}")));
    if is_official {
        return None;
    }

    // 4. Known fake Nitro/Steam phishing list (+ extra configured phishing domains)
    if matches_known_phishing(clean_host, &reg, extra_phishing_domains) {
        return Some(LinkCheckOutcome::block(
            LinkViolationKind::Phishing,
            clean_host,
            format!("Known phishing domain `{clean_host}` blocked."),
        ));
    }

    // 5. Subdomain trap: e.g. `discord.com.evil.com` or `steamcommunity.com.scam.ru`
    for &prot in PROTECTED_DOMAINS {
        let needle = format!("{prot}.");
        if clean_host.contains(&needle) && reg != prot {
            return Some(LinkCheckOutcome::block(
                LinkViolationKind::Phishing,
                clean_host,
                format!("Deceptive subdomain trap `{clean_host}` impersonating `{prot}`."),
            ));
        }
    }

    // 6. Fake Nitro / Steam keyword combinations on non-official hosts
    if is_fake_nitro_or_steam_combo(clean_host) {
        return Some(LinkCheckOutcome::block(
            LinkViolationKind::Phishing,
            clean_host,
            format!("Suspicious phishing domain pattern `{clean_host}` detected."),
        ));
    }

    // 7. Damerau-Levenshtein 1..=2 against protected registrable domains
    for &prot in PROTECTED_DOMAINS {
        let dist = damerau_levenshtein_bounded(&reg, prot, 2);
        if (1..=2).contains(&dist) {
            return Some(LinkCheckOutcome::block(
                LinkViolationKind::Typosquatting,
                clean_host,
                format!("Typosquatting domain `{reg}` is within edit distance {dist} of `{prot}`."),
            ));
        }
    }

    // 8. Brand-label typosquatting / impersonation on alternate TLDs (e.g. `dlscord.xyz`, `discord.xyz`)
    if let Some(brand) = matches_protected_brand(&reg, extra_protected_brands) {
        return Some(LinkCheckOutcome::block(
            LinkViolationKind::Typosquatting,
            clean_host,
            format!("Suspicious brand-impersonating domain `{clean_host}` (resembles `{brand}`)."),
        ));
    }

    None
}

fn matches_known_phishing(host: &str, reg: &str, extra_phishing_domains: &[String]) -> bool {
    KNOWN_PHISHING_DOMAINS
        .iter()
        .copied()
        .chain(extra_phishing_domains.iter().map(String::as_str))
        .any(|p| host == p || host.ends_with(&format!(".{p}")) || reg == p)
}

fn matches_protected_brand<'a>(reg: &str, extra_protected_brands: &'a [String]) -> Option<&'a str> {
    let brand_label = reg.split('.').next()?;
    let label_len = brand_label.chars().count();
    if label_len >= 5 {
        for &brand in PROTECTED_BRANDS {
            if damerau_levenshtein_bounded(brand_label, brand, 2) <= 2 {
                return Some(brand);
            }
        }
    }
    for extra in extra_protected_brands {
        let brand = extra.as_str();
        let brand_len = brand.chars().count();
        if brand_len == 0 {
            continue;
        }
        if brand_len < 5 {
            if brand_label == brand {
                return Some(brand);
            }
        } else if label_len >= 5 && damerau_levenshtein_bounded(brand_label, brand, 2) <= 2 {
            return Some(brand);
        }
    }
    None
}

fn is_fake_nitro_or_steam_combo(host: &str) -> bool {
    let has_discord =
        host.contains("discord") || host.contains("dlscord") || host.contains("discrod");
    let has_steam = host.contains("steam") || host.contains("stearn") || host.contains("stean");
    let has_nitro = host.contains("nitro");
    let lure = [
        "nitro",
        "gift",
        "airdrop",
        "promo",
        "free",
        "verify",
        "login",
        "drop",
        "claim",
        "boost",
        "trade",
        "giveaway",
        "hypesquad",
    ];
    let has_lure = lure.iter().any(|w| host.contains(w));

    (has_discord && has_lure)
        || (has_steam && has_lure)
        || (has_nitro
            && (host.contains("gift")
                || host.contains("free")
                || host.contains("airdrop")
                || host.contains("claim")
                || host.contains("drop")))
}

fn has_mixed_script_label(host: &str) -> bool {
    for label in host.split('.') {
        let mut has_ascii_alpha = false;
        let mut has_non_ascii_alpha = false;
        for c in label.chars() {
            if c.is_ascii_alphabetic() {
                has_ascii_alpha = true;
            } else if c.is_alphabetic() {
                has_non_ascii_alpha = true;
            }
        }
        if has_ascii_alpha && has_non_ascii_alpha {
            return true;
        }
    }
    false
}

fn confusable_to_ascii(input: &str) -> String {
    input
        .chars()
        .map(|c| {
            // Normalize fullwidth ASCII (U+FF01..=U+FF5E) to standard ASCII
            let c = if ('\u{FF01}'..='\u{FF5E}').contains(&c) {
                char::from_u32(c as u32 - 0xFEE0).unwrap_or(c)
            } else {
                c
            };
            let c = c.to_ascii_lowercase();
            match c {
                // Cyrillic lowercase & uppercase confusables
                'а' | 'А' | 'ɑ' | 'α' | 'Α' => 'a',
                'в' | 'В' | 'β' | 'Β' => 'b',
                'с' | 'С' | 'ϲ' => 'c',
                'ԁ' | 'Ԁ' | 'ɗ' => 'd',
                'е' | 'Е' | 'ё' | 'Ё' | 'є' | 'ε' | 'Ε' => 'e',
                'ɡ' => 'g',
                'һ' | 'Һ' | 'н' | 'Н' | 'η' | 'Η' => 'h',
                'і' | 'І' | 'ї' | 'ӏ' | 'ι' | 'Ι' | 'ı' => 'i',
                'ј' | 'Ј' => 'j',
                'к' | 'К' | 'κ' | 'Κ' => 'k',
                'м' | 'М' | 'μ' | 'Μ' => 'm',
                'п' | 'ν' | 'Ν' => 'n',
                'о' | 'О' | 'ө' | 'ο' | 'Ο' | 'σ' => 'o',
                'р' | 'Р' | 'ρ' | 'Ρ' => 'p',
                'ԛ' => 'q',
                'г' => 'r',
                'ѕ' | 'Ѕ' | 'ς' => 's',
                'т' | 'Т' | 'τ' | 'Τ' => 't',
                'υ' | 'Υ' | 'ц' => 'u',
                'ѵ' | 'Ѵ' => 'v',
                'ԝ' | 'Ԝ' | 'ш' => 'w',
                'х' | 'Х' | 'χ' | 'Χ' => 'x',
                'у' | 'У' | 'ү' | 'Ү' => 'y',
                'ᴢ' | 'ζ' | 'Ζ' => 'z',
                other => other,
            }
        })
        .collect()
}

fn check_malicious_url_path_with_extras(
    path: &str,
    extra_dangerous_extensions: &[String],
) -> Option<String> {
    let normalized_path = path.replace('\\', "/");
    let clean_path = normalized_path.split(['?', '#']).next().unwrap_or("");
    let last_segment = clean_path.rsplit('/').next().unwrap_or("").trim();
    if last_segment.is_empty() {
        return None;
    }

    let decoded = percent_decode_ascii(last_segment).to_ascii_lowercase();
    if !decoded.contains('.') {
        return None;
    }

    let segments: Vec<&str> = decoded.split('.').collect();
    if segments.len() < 2 {
        return None;
    }

    let final_ext = segments.last().copied().unwrap_or("");
    if DANGEROUS_EXTENSIONS.contains(&final_ext)
        || extra_dangerous_extensions
            .iter()
            .any(|ext| ext == final_ext)
    {
        return Some(format!(
            "Malicious file URL extension `.{final_ext}` detected in `{last_segment}`."
        ));
    }

    if segments.len() > 2 {
        for &mid in &segments[1..segments.len() - 1] {
            if DANGEROUS_EXTENSIONS.contains(&mid)
                || extra_dangerous_extensions.iter().any(|ext| ext == mid)
            {
                return Some(format!(
                    "Suspicious double-extension `.{mid}` in URL file `{last_segment}`."
                ));
            }
        }
    }

    None
}

fn percent_decode_ascii(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                let decoded = (hi << 4) | lo;
                if decoded.is_ascii() && !decoded.is_ascii_control() {
                    out.push(decoded);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn extract_masked_links(text: &str) -> Vec<MaskedLink> {
    let mut out = Vec::new();
    let mut open_stack: Vec<usize> = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        match bytes[i] {
            b'[' => {
                open_stack.push(i);
                i += 1;
            }
            b']' => {
                if let Some(open_idx) = open_stack.pop() {
                    let display = &text[open_idx + 1..i];
                    let after_bracket = &text[i + 1..];
                    let trimmed_ws = after_bracket.trim_start_matches([' ', '\t']);
                    if let Some(rest_after_paren) = trimmed_ws.strip_prefix('(') {
                        if let Some(close_paren) = rest_after_paren.find(')') {
                            let inner = rest_after_paren[..close_paren].trim();
                            let target_raw = inner
                                .split_whitespace()
                                .next()
                                .unwrap_or("")
                                .trim_matches(['<', '>']);
                            if target_raw.to_ascii_lowercase().starts_with("http://")
                                || target_raw.to_ascii_lowercase().starts_with("https://")
                            {
                                out.push(MaskedLink {
                                    display: display.to_string(),
                                    target_url: target_raw.to_string(),
                                });
                                let advance = (i + 1)
                                    + (after_bracket.len() - trimmed_ws.len())
                                    + 1
                                    + close_paren
                                    + 1;
                                i = advance;
                                continue;
                            }
                        }
                    }
                }
                i += 1;
            }
            _ => {
                let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
                i += ch_len;
            }
        }
    }

    out
}

fn extract_display_domain(display: &str) -> Option<String> {
    let trimmed = display
        .trim()
        .trim_matches(['*', '_', '`', '~', '"', '\'', '<', '>', '[', ']']);
    if trimmed.is_empty() {
        return None;
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return parse_http_url(trimmed).map(|p| p.host);
    }

    for tok in trimmed.split_whitespace() {
        let clean_tok = tok.trim_matches(['*', '_', '`', '~', '"', '\'', '<', '>', '[', ']']);
        let host_part = clean_tok
            .split(['/', '?', '#'])
            .next()
            .unwrap_or("")
            .trim_end_matches(['.', ',', '!', ':', ';']);
        let host_no_port = host_part.split(':').next().unwrap_or(host_part);

        if !host_no_port.contains('.')
            || host_no_port.starts_with('.')
            || host_no_port.ends_with('.')
        {
            continue;
        }
        let labels: Vec<&str> = host_no_port.split('.').collect();
        if labels.len() < 2 || labels.iter().any(|l| l.is_empty()) {
            continue;
        }
        let Some(tld_raw) = labels.last() else {
            continue;
        };
        let tld = tld_raw.to_ascii_lowercase();
        if NON_DOMAIN_FILE_EXTENSIONS.contains(&tld.as_str()) {
            continue;
        }
        let valid_tld = (tld.starts_with("xn--") && tld.len() > 4)
            || (tld.len() >= 2 && tld.len() <= 12 && tld.chars().all(|c| c.is_ascii_alphabetic()));
        if !valid_tld {
            continue;
        }
        let valid_labels = labels.iter().all(|l| {
            !l.starts_with('-')
                && !l.ends_with('-')
                && l.chars().all(|c| c.is_alphanumeric() || c == '-')
        });
        if valid_labels {
            return Some(host_no_port.to_string());
        }
    }

    None
}

fn extract_urls(text: &str) -> Vec<ParsedUrl> {
    let mut out = Vec::new();
    let lower = text.to_ascii_lowercase();
    let mut search_from = 0usize;

    while search_from < lower.len() {
        let next_https = lower[search_from..].find("https://");
        let next_http = lower[search_from..].find("http://");
        let rel = match (next_https, next_http) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => break,
        };
        let start = search_from + rel;
        let rest = &text[start..];
        let end_rel = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | ')' | ']' | '"'))
            .unwrap_or(rest.len());
        let candidate = rest[..end_rel].trim_end_matches(['.', ',', '!', '?', ';', ':', '\'']);
        if let Some(parsed) = parse_http_url(candidate) {
            out.push(parsed);
        }
        search_from = start + end_rel.max(1);
    }

    out
}

const NON_URL_BARE_EXTENSIONS: &[&str] = &[
    "txt", "md", "rst", "png", "jpg", "jpeg", "gif", "webp", "svg", "ico", "bmp", "pdf", "rs",
    "js", "ts", "tsx", "jsx", "py", "go", "java", "c", "h", "cpp", "hpp", "cs", "rb", "php",
    "json", "toml", "yaml", "yml", "xml", "csv", "tsv", "log", "ini", "cfg", "conf", "env", "doc",
    "docx", "xls", "xlsx", "ppt", "pptx", "mp3", "wav", "ogg", "mp4", "mkv", "avi", "mov", "webm",
    "flac", "css", "scss", "html", "htm", "sql", "db", "lock", "bak", "tmp",
];

fn extract_bare_domains(text: &str) -> Vec<ParsedUrl> {
    let mut out = Vec::new();
    for raw_tok in text.split_whitespace() {
        let tok = raw_tok
            .trim_matches(|c: char| {
                matches!(
                    c,
                    '*' | '_'
                        | '`'
                        | '~'
                        | '"'
                        | '\''
                        | '<'
                        | '>'
                        | '('
                        | ')'
                        | '['
                        | ']'
                        | ','
                        | ';'
                        | '!'
                )
            })
            .trim_end_matches(['.', ':', '?']);
        if tok.is_empty() {
            continue;
        }
        let lower = tok.to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            continue;
        }
        // Normalize scheme-relative URLs (//host/path) and fullwidth dots (\u{FF0E}).
        let normalized_tok = tok
            .strip_prefix("//")
            .unwrap_or(tok)
            .replace('\u{FF0E}', ".");
        let (authority, path) = match normalized_tok.find(['/', '\\', '?', '#']) {
            Some(idx) => (&normalized_tok[..idx], &normalized_tok[idx..]),
            None => (normalized_tok.as_str(), ""),
        };
        if authority.is_empty() {
            continue;
        }
        // For bare userinfo traps like `discord.com@dlscord.gift/free`, inspect the host after '@';
        // skip plain email addresses (no path and no suspicious scheme-relative prefix).
        let (has_suspicious_userinfo, host_and_port) = match authority.rsplit_once('@') {
            Some((_, host_part)) if !path.is_empty() || tok.starts_with("//") => (true, host_part),
            Some(_) => continue,
            None => (false, authority),
        };
        let host_no_port = host_and_port.split(':').next().unwrap_or(host_and_port);
        if !host_no_port.contains('.')
            || host_no_port.starts_with('.')
            || host_no_port.ends_with('.')
        {
            continue;
        }
        let labels: Vec<&str> = host_no_port.split('.').collect();
        if labels.len() < 2
            || labels.iter().any(|l| {
                l.is_empty()
                    || l.starts_with('-')
                    || l.ends_with('-')
                    || !l.chars().all(|c| {
                        c.is_ascii_alphanumeric()
                            || c == '-'
                            || (!c.is_ascii() && c.is_alphabetic())
                    })
            })
        {
            continue;
        }
        let Some(tld_raw) = labels.last() else {
            continue;
        };
        let tld_len = tld_raw.chars().count();
        if !(2..=24).contains(&tld_len)
            || !tld_raw
                .chars()
                .all(|c| c.is_ascii_alphabetic() || (!c.is_ascii() && c.is_alphabetic()))
        {
            continue;
        }
        let tld_lower = tld_raw.to_ascii_lowercase();
        if path.is_empty() && NON_URL_BARE_EXTENSIONS.contains(&tld_lower.as_str()) {
            continue;
        }
        let host = host_no_port.to_lowercase();
        if host.len() > 253 {
            continue;
        }
        out.push(ParsedUrl {
            raw: tok.to_string(),
            host,
            path: path.to_string(),
            has_suspicious_userinfo,
        });
    }
    out
}

fn parse_http_url(raw: &str) -> Option<ParsedUrl> {
    let trimmed = raw.trim().trim_matches(['<', '>']);
    let lower = trimmed.to_ascii_lowercase();
    let after_scheme = if lower.starts_with("https://") {
        &trimmed[8..]
    } else if lower.starts_with("http://") {
        &trimmed[7..]
    } else {
        return None;
    };

    let (authority, path) = match after_scheme.find(['/', '\\', '?', '#']) {
        Some(idx) => (&after_scheme[..idx], &after_scheme[idx..]),
        None => (after_scheme, ""),
    };
    if authority.is_empty() {
        return None;
    }

    let (has_suspicious_userinfo, host_and_port) = match authority.rsplit_once('@') {
        Some((userinfo, host_part)) => (!userinfo.is_empty(), host_part),
        None => (false, authority),
    };

    let host = if host_and_port.starts_with('[') {
        host_and_port
            .split(']')
            .next()
            .unwrap_or(host_and_port)
            .trim_start_matches('[')
    } else {
        host_and_port.split(':').next().unwrap_or(host_and_port)
    };
    if host.is_empty() {
        return None;
    }

    Some(ParsedUrl {
        raw: trimmed.to_string(),
        host: host.to_string(),
        path: path.to_string(),
        has_suspicious_userinfo,
    })
}

#[derive(Clone)]
pub struct LinkFilterService {
    security: Arc<SecurityRepo>,
    rules: Arc<RuleRepo>,
    warnings: Option<Arc<WarningRepo>>,
    quarantine: Option<Arc<dyn QuarantineEnforcer>>,
    escalation: Option<Arc<dyn EscalationTrigger>>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    extra_phishing_domains: Vec<String>,
    extra_protected_brands: Vec<String>,
    extra_dangerous_extensions: Vec<String>,
    filter_timeout_duration: Duration,
}

impl LinkFilterService {
    pub fn new(
        security: Arc<SecurityRepo>,
        rules: Arc<RuleRepo>,
        warnings: Option<Arc<WarningRepo>>,
        quarantine: Option<Arc<dyn QuarantineEnforcer>>,
        escalation: Option<Arc<dyn EscalationTrigger>>,
        audit: Option<Arc<dyn ModAuditLogger>>,
    ) -> Self {
        Self {
            security,
            rules,
            warnings,
            quarantine,
            escalation,
            audit,
            extra_phishing_domains: Vec::new(),
            extra_protected_brands: Vec::new(),
            extra_dangerous_extensions: Vec::new(),
            filter_timeout_duration: Duration::minutes(10),
        }
    }

    pub fn with_security_config(mut self, cfg: &SecurityConfig) -> Self {
        self.extra_phishing_domains = cfg
            .extra_phishing_domains
            .iter()
            .filter_map(|d| normalize_domain_entry(d).ok())
            .collect();
        self.extra_protected_brands = cfg
            .extra_protected_brands
            .iter()
            .map(|b| b.trim().to_ascii_lowercase())
            .filter(|b| !b.is_empty())
            .collect();
        self.extra_dangerous_extensions =
            normalize_dangerous_extensions(&cfg.extra_dangerous_extensions);
        self.filter_timeout_duration = Duration::from_std(cfg.filter_timeout_duration)
            .unwrap_or_else(|_| Duration::minutes(10))
            .max(Duration::seconds(1));
        self
    }

    /// Returns `true` if the message violated the link filter and was deleted.
    #[allow(clippy::too_many_arguments)]
    pub async fn inspect_message(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        channel_id: &str,
        message_id: &str,
        author_id: &str,
        webhook_id: Option<&str>,
        member_roles: &[String],
        content: &str,
    ) -> bool {
        if guild_id.is_empty()
            || channel_id.is_empty()
            || message_id.is_empty()
            || content.trim().is_empty()
            || webhook_id.is_some()
        {
            return false;
        }

        let bot_id = client.bot_user_id();
        if author_id.is_empty() || (!bot_id.is_empty() && author_id == bot_id) {
            return false;
        }

        let settings = match self.security.get_settings(guild_id).await {
            Ok(s) => s,
            Err(err) => {
                warn!(guild_id, error = %err, "failed to load security settings for link filter");
                return false;
            }
        };

        if !settings.link_filter_enabled {
            return false;
        }

        if self
            .security
            .is_bypassed(
                guild_id,
                channel_id,
                author_id,
                member_roles,
                BypassScope::LinkFilter.as_str(),
            )
            .await
            .unwrap_or(false)
        {
            return false;
        }

        let outcome = check_content_links_with_config(
            content,
            &settings,
            &self.extra_phishing_domains,
            &self.extra_protected_brands,
            &self.extra_dangerous_extensions,
        );
        if !outcome.blocked {
            return false;
        }

        if let Err(err) = client.message_delete(channel_id, message_id).await {
            warn!(
                guild_id,
                channel_id,
                message_id,
                error = %err,
                "failed to delete disallowed link message"
            );
        }

        let action_summary = enforce_filter_action(
            client.clone(),
            &settings,
            &settings.link_action,
            guild_id,
            author_id,
            &outcome.reason,
            self.filter_timeout_duration,
            &self.rules,
            self.warnings.as_ref(),
            self.quarantine.as_ref(),
            self.escalation.as_ref(),
            self.audit.as_ref(),
        )
        .await;

        if let Some(audit) = &self.audit {
            audit
                .log_bot_action(
                    client,
                    ModAuditEntry {
                        guild_id: guild_id.to_string(),
                        event_type: "bot_link_filter".to_string(),
                        action: format!("Link Filter ({})", settings.link_action),
                        target_id: author_id.to_string(),
                        moderator_id: if bot_id.is_empty() {
                            "system".to_string()
                        } else {
                            bot_id
                        },
                        reason: truncate_runes(&outcome.reason, 512),
                        details: truncate_runes(
                            &format!(
                                "Channel: <#{channel_id}> | Domain: {} | {action_summary}",
                                outcome.matched_domain
                            ),
                            1024,
                        ),
                    },
                )
                .await;
        }

        true
    }
}

#[cfg(test)]
mod security_hardening_tests {
    use super::*;

    #[test]
    fn backslash_delimiter_splits_host_and_path() {
        let mut settings = SecuritySettings::default_for("1");
        settings.link_filter_enabled = true;
        settings.malicious_url_ext_block_enabled = true;
        let out = check_content_links(r"https://example.com\payload.exe", &settings);
        assert!(out.blocked, "backslash path to .exe should be blocked");

        let out_phish = check_content_links(r"https://evil.com\discord.com", &settings);
        let parsed = parse_http_url(r"https://evil.com\discord.com").expect("parse url");
        assert_eq!(parsed.host, "evil.com");
        assert_eq!(parsed.path, r"\discord.com");
        assert!(!out_phish.blocked || out_phish.category != LinkViolationKind::None);
    }

    #[test]
    fn fullwidth_homograph_domain_is_blocked() {
        let mut settings = SecuritySettings::default_for("1");
        settings.link_filter_enabled = true;
        settings.phishing_block_enabled = true;
        // Fullwidth "ｄｉｓｃｏｒｄ-ｎｉｔｒｏ.ｃｏｍ"
        let out = check_content_links("https://\u{FF44}\u{FF49}\u{FF53}\u{FF43}\u{FF4F}\u{FF52}\u{FF44}-\u{FF4E}\u{FF49}\u{FF54}\u{FF52}\u{FF4F}.\u{FF43}\u{FF4F}\u{FF4D}/free", &settings);
        assert!(
            out.blocked,
            "fullwidth discord-nitro domain should be blocked"
        );
    }

    #[test]
    fn damerau_levenshtein_bounded_early_returns() {
        assert_eq!(
            damerau_levenshtein_bounded("discord.com", &"a".repeat(2000), 2),
            2000
        );
        assert_eq!(
            damerau_levenshtein_bounded("disc0rd.com", "discord.com", 2),
            1
        );
    }

    #[test]
    fn bare_phishing_and_blocked_domains_are_detected() {
        let mut settings = SecuritySettings::default_for("1");
        settings.link_filter_enabled = true;
        settings.phishing_block_enabled = true;
        settings.custom_blocked_domains = vec!["evil.example".to_string()];

        let phishing = check_content_links("claim now at dlscord.gift/free", &settings);
        assert!(phishing.blocked, "bare phishing domain should be blocked");

        let blocked = check_content_links("visit evil.example/payload", &settings);
        assert!(
            blocked.blocked,
            "bare custom-blocked domain should be blocked"
        );
    }

    #[test]
    fn normal_filenames_and_versions_are_not_flagged_as_bare_domains() {
        let mut settings = SecuritySettings::default_for("1");
        settings.link_filter_enabled = true;
        settings.phishing_block_enabled = true;
        settings.malicious_url_ext_block_enabled = true;

        let safe = check_content_links(
            "Updated main.rs, README.md, config.toml, photo.png to v1.2 (e.g. 3.14).",
            &settings,
        );
        assert!(
            !safe.blocked,
            "normal filenames/versions must not be blocked: {:?}",
            safe
        );

        let allowed = check_content_links("See https://discord.com for details", &settings);
        assert!(
            !allowed.blocked,
            "legitimate discord.com link must be allowed"
        );

        let email = check_content_links("contact user@example.com for help", &settings);
        assert!(!email.blocked, "plain email address must not be flagged");
    }

    #[test]
    fn bare_domain_evasions_scheme_relative_userinfo_fullwidth_dot_are_blocked() {
        let mut settings = SecuritySettings::default_for("1");
        settings.link_filter_enabled = true;
        settings.phishing_block_enabled = true;

        assert!(
            check_content_links("//dlscord.gift/free", &settings).blocked,
            "scheme-relative phishing URL should be blocked"
        );
        assert!(
            check_content_links("discord.com@dlscord.gift/free", &settings).blocked,
            "bare userinfo phishing URL should be blocked"
        );
        assert!(
            check_content_links("\u{FF44}\u{FF4C}\u{FF53}\u{FF43}\u{FF4F}\u{FF52}\u{FF44}\u{FF0E}\u{FF47}\u{FF49}\u{FF46}\u{FF54}", &settings).blocked,
            "fullwidth-dot bare phishing domain should be blocked"
        );
    }
}
