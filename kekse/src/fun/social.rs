use std::sync::Arc;

use chrono::Utc;
use tracing::error;

use crate::bot::client::DiscordClient;
use crate::bot::router::{reply_ephemeral, Router};
use crate::bot::types::{
    ActionRow, ApplicationCommandData, ButtonStyle, CommandChoice, CommandDef, CommandKind,
    CommandOptionDef, CommandOptionType, Component, Embed, EmbedField, EmbedFooter, EmbedThumbnail,
    Interaction, InteractionResponse, InteractionResponseData, InteractionResponseType,
    EPHEMERAL_FLAG,
};
use crate::fun::helpers;
use crate::i18n::{pick, tr_de_loc, Locale};
use crate::store::fun_repo::{FamilyInfo, GameStats, MarriageRecord, UserInteractionSummary};
use crate::store::FunRepo;

pub const MARRY_UI_PREFIX: &str = "fun_marry:";
const MARRIAGE_COLOR: u32 = 0xF5B731;
const DEFAULT_RING: &str = "Gold Ring";

const RING_CHOICES: &[&str] = &[
    "Diamond Ring",
    "Gold Ring",
    "Rose Gold Ring",
    "Obsidian Band",
    "Cookie Ring",
];

const AFFECTION_ACTIONS: &[&str] = &["hug", "kiss", "pat", "cuddle"];
const COMBAT_ACTIONS: &[&str] = &["slap", "bonk", "punch", "kick", "bite", "yeet", "bully"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyVibe {
    pub date_utc: String,
    pub score: u8,
    pub color_name: &'static str,
    pub color_hex: u32,
    pub bar: String,
    pub mood_title: &'static str,
    pub reading: &'static str,
}

const VIBE_PALETTE: &[(&str, u32)] = &[
    ("Solar Gold", 0xF5B731),
    ("Electric Cyan", 0x00D1FF),
    ("Sakura Pink", 0xFF7EB6),
    ("Royal Violet", 0x7B61FF),
    ("Mint Glow", 0x2EE59D),
    ("Ember Coral", 0xFF6B6B),
    ("Midnight Indigo", 0x4F46E5),
    ("Amber Honey", 0xF59E0B),
    ("Arctic Ice", 0x7DD3FC),
    ("Emerald Spark", 0x10B981),
    ("Velvet Plum", 0xA855F7),
    ("Peach Fizz", 0xFB923C),
];

const VIBE_LOW_READINGS: &[(&str, &str)] = &[
    (
        "Low-Battery Gremlin",
        "Today is strictly a blanket, snacks, and pretending your inbox does not exist kind of day.",
    ),
    (
        "Chaotic Drizzle",
        "Small inconveniences are plotting against you, so counter them aggressively with iced coffee.",
    ),
    (
        "Nap Enthusiast",
        "Your aura says 'read-only mode'. Handle only the quests that drop actual cookies.",
    ),
];

const VIBE_MID_READINGS: &[(&str, &str)] = &[
    (
        "Steady Cruiser",
        "Your signal is clean and balanced. Great day to finish one nagging task and brag about it.",
    ),
    (
        "Cozy Wavelength",
        "You radiate dependable side-quest energy—good humor, sharp timing, zero unnecessary drama.",
    ),
    (
        "Curious Spark",
        "Something oddly wholesome is about to pop up in your chat. Keep your reaction memes ready.",
    ),
];

const VIBE_HIGH_READINGS: &[(&str, &str)] = &[
    (
        "Main-Character Energy",
        "The universe handed you the aux cord today. Whatever you pitch next is going to land cleanly.",
    ),
    (
        "Golden Aura",
        "Peak charm and crisp instincts. You could probably win an argument against a vending machine.",
    ),
    (
        "Unstoppable Momentum",
        "High luck, clean focus, and immaculate timing. Spend this boost on something fun and bold.",
    ),
];

fn fnv1a_64(data: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in data {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn splitmix64(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e3779b97f4a7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

/// Computes a deterministic daily vibe reading for `(user_id, date_utc)`.
pub fn compute_daily_vibe(user_id: &str, date_utc: &str) -> DailyVibe {
    let mut buf = Vec::with_capacity(user_id.len() + 1 + date_utc.len());
    buf.extend_from_slice(user_id.trim().as_bytes());
    buf.push(0x1F);
    buf.extend_from_slice(date_utc.trim().as_bytes());

    let h1 = splitmix64(fnv1a_64(&buf));
    let h2 = splitmix64(h1);
    let h3 = splitmix64(h2);

    let score = (h1 % 101) as u8;
    let (color_name, color_hex) = VIBE_PALETTE[(h2 as usize) % VIBE_PALETTE.len()];

    let pool = if score < 35 {
        VIBE_LOW_READINGS
    } else if score < 70 {
        VIBE_MID_READINGS
    } else {
        VIBE_HIGH_READINGS
    };
    let (mood_title, reading) = pool[(h3 as usize) % pool.len()];
    let bar = helpers::progress_bar(score, 12);

    DailyVibe {
        date_utc: date_utc.trim().to_string(),
        score,
        color_name,
        color_hex,
        bar,
        mood_title,
        reading,
    }
}

pub struct SocialService {
    fun_repo: Arc<FunRepo>,
    default_embed_color: u32,
}

impl SocialService {
    pub fn new(fun_repo: Arc<FunRepo>, default_embed_color: u32) -> Self {
        Self {
            fun_repo,
            default_embed_color,
        }
    }

    async fn handle_marriage(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let locale = Locale::from_interaction(&interaction);
        let Some(data) = interaction.application_command_data() else {
            return;
        };
        let Some((sub, sub_opts)) = data.subcommand() else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Please choose a `/marriage` subcommand.",
                    "Lütfen bir `/marriage` alt komutu seçin.",
                    "Bitte wähle einen `/marriage`-Unterbefehl.",
                ),
            )
            .await;
            return;
        };

        let (invoker_id, invoker_name, invoker_avatar) = helpers::invoker_info(&interaction);
        if invoker_id.is_empty() {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Could not identify user.",
                    "Kullanıcı belirlenemedi.",
                    "Benutzer konnte nicht identifiziert werden.",
                ),
            )
            .await;
            return;
        }

        match sub {
            "propose" => {
                let Some(target_id) = ApplicationCommandData::get_sub_user_id(sub_opts, "user")
                else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Please pick a user.",
                            "Lütfen bir kullanıcı seçin.",
                            "Bitte wähle einen Benutzer.",
                        ),
                    )
                    .await;
                    return;
                };
                if target_id == invoker_id {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "You can't propose to yourself!",
                            "Kendine evlilik teklif edemezsin!",
                            "Du kannst dir nicht selbst einen Antrag machen!",
                        ),
                    )
                    .await;
                    return;
                }
                let target_is_bot = data.get_resolved_user(target_id).is_some_and(|u| u.bot)
                    || target_id == client.bot_user_id();
                if target_is_bot {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Bots can't get married — try proposing to a human!",
                            "Botlar evlenemez — bir insana teklif etmeyi dene!",
                            "Bots können nicht heiraten — versuche es bei einem Menschen!",
                        ),
                    )
                    .await;
                    return;
                }
                let ring = ApplicationCommandData::get_sub_string(sub_opts, "ring")
                    .map(str::trim)
                    .filter(|r| !r.is_empty())
                    .unwrap_or(DEFAULT_RING);
                let ring_display = localize_ring(ring, locale);

                match self
                    .fun_repo
                    .create_proposal(&invoker_id, target_id, ring)
                    .await
                {
                    Ok(proposal) => {
                        let embed = Embed {
                            title: pick(
                                locale,
                                "Marriage Proposal",
                                "Evlilik Teklifi",
                                "Heiratsantrag",
                            )
                            .to_string(),
                            description: match locale {
                                Locale::En => format!(
                                    "<@{invoker_id}> is proposing to <@{target_id}> with a **{ring}**!\n\nWill you accept?"
                                ),
                                Locale::Tr => format!(
                                    "<@{invoker_id}>, <@{target_id}> kullanıcısına **{ring_display}** ile evlilik teklif ediyor!\n\nKabul ediyor musun?"
                                ),
                                Locale::De => format!(
                                    "<@{invoker_id}> macht <@{target_id}> mit einem **{ring_display}** einen Heiratsantrag!\n\nNimmst du an?"
                                ),
                            },
                            color: Some(MARRIAGE_COLOR),
                            thumbnail: if invoker_avatar.is_empty() {
                                None
                            } else {
                                Some(EmbedThumbnail {
                                    url: invoker_avatar,
                                })
                            },
                            footer: Some(EmbedFooter {
                                text: match locale {
                                    Locale::En => format!("Proposed by {invoker_name}"),
                                    Locale::Tr => format!("Teklif eden: {invoker_name}"),
                                    Locale::De => format!("Antrag von {invoker_name}"),
                                },
                                ..Default::default()
                            }),
                            ..Default::default()
                        };
                        let components = vec![ActionRow {
                            components: vec![
                                Component::Button {
                                    custom_id: format!("{MARRY_UI_PREFIX}acc:{}", proposal.id),
                                    label: pick(locale, "Accept", "Kabul Et", "Annehmen")
                                        .to_string(),
                                    style: ButtonStyle::Success,
                                    disabled: false,
                                    url: None,
                                },
                                Component::Button {
                                    custom_id: format!("{MARRY_UI_PREFIX}dec:{}", proposal.id),
                                    label: pick(locale, "Decline", "Reddet", "Ablehnen")
                                        .to_string(),
                                    style: ButtonStyle::Danger,
                                    disabled: false,
                                    url: None,
                                },
                            ],
                        }];
                        respond(
                            client.as_ref(),
                            &interaction,
                            InteractionResponse {
                                kind: InteractionResponseType::ChannelMessageWithSource,
                                data: Some(InteractionResponseData {
                                    embeds: vec![embed],
                                    components,
                                    ..Default::default()
                                }),
                            },
                        )
                        .await;
                    }
                    Err(err) => {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            &friendly_marriage_error(&err.to_string(), locale),
                        )
                        .await;
                    }
                }
            }
            "status" => {
                let target_id = ApplicationCommandData::get_sub_user_id(sub_opts, "user")
                    .unwrap_or(&invoker_id);
                let target_avatar =
                    target_avatar_url(data, target_id, &invoker_id, &invoker_avatar);
                match self.fun_repo.get_marriage(target_id).await {
                    Ok(Some(record)) => {
                        let partner = record.partner_of(target_id);
                        let (days, hours) = duration_days_hours(record.married_at_ms);
                        let embed = Embed {
                            title: pick(
                                locale,
                                "Marriage Status",
                                "Evlilik Durumu",
                                "Ehestatus",
                            )
                            .to_string(),
                            description: match locale {
                                Locale::En => {
                                    format!("<@{target_id}> is married to <@{partner}>!")
                                }
                                Locale::Tr => {
                                    format!("<@{target_id}>, <@{partner}> ile evli!")
                                }
                                Locale::De => {
                                    format!("<@{target_id}> ist mit <@{partner}> verheiratet!")
                                }
                            },
                            color: Some(MARRIAGE_COLOR),
                            fields: vec![
                                EmbedField {
                                    name: pick(locale, "Ring", "Yüzük", "Ring").to_string(),
                                    value: localize_ring(&record.ring, locale).to_string(),
                                    inline: true,
                                },
                                EmbedField {
                                    name: pick(
                                        locale,
                                        "Together For",
                                        "Birlikte Geçen Süre",
                                        "Zusammen seit",
                                    )
                                    .to_string(),
                                    value: match locale {
                                        Locale::En => format!("{days} days, {hours} hours"),
                                        Locale::Tr => format!("{days} gün, {hours} saat"),
                                        Locale::De => format!("{days} Tagen, {hours} Stunden"),
                                    },
                                    inline: true,
                                },
                            ],
                            thumbnail: target_avatar.map(|url| EmbedThumbnail { url }),
                            ..Default::default()
                        };
                        respond_embed(client.as_ref(), &interaction, embed, 0).await;
                    }
                    Ok(None) => {
                        let embed = Embed {
                            title: pick(
                                locale,
                                "Marriage Status",
                                "Evlilik Durumu",
                                "Ehestatus",
                            )
                            .to_string(),
                            description: match locale {
                                Locale::En => format!("<@{target_id}> — Currently single"),
                                Locale::Tr => format!("<@{target_id}> — Şu anda bekâr"),
                                Locale::De => format!("<@{target_id}> — Derzeit ledig"),
                            },
                            color: Some(self.default_embed_color),
                            thumbnail: target_avatar.map(|url| EmbedThumbnail { url }),
                            ..Default::default()
                        };
                        respond_embed(client.as_ref(), &interaction, embed, 0).await;
                    }
                    Err(err) => {
                        error!(error = %err, "failed to load marriage status");
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            pick(
                                locale,
                                "Could not load marriage status right now.",
                                "Evlilik durumu şu anda yüklenemedi.",
                                "Der Ehestatus konnte gerade nicht geladen werden.",
                            ),
                        )
                        .await;
                    }
                }
            }
            "divorce" => match self.fun_repo.get_marriage(&invoker_id).await {
                Ok(Some(record)) => {
                    let partner = record.partner_of(&invoker_id);
                    let embed = Embed {
                        title: pick(
                            locale,
                            "Confirm Divorce",
                            "Boşanmayı Onayla",
                            "Scheidung bestätigen",
                        )
                        .to_string(),
                        description: match locale {
                            Locale::En => format!(
                                "Are you sure you want to divorce <@{partner}>? This will end your marriage immediately."
                            ),
                            Locale::Tr => format!(
                                "<@{partner}> ile boşanmak istediğine emin misin? Bu işlem evliliğini hemen sonlandırır."
                            ),
                            Locale::De => format!(
                                "Bist du sicher, dass du dich von <@{partner}> scheiden lassen möchtest? Dadurch endet eure Ehe sofort."
                            ),
                        },
                        color: Some(0xED4245),
                        ..Default::default()
                    };
                    let components = vec![ActionRow {
                        components: vec![
                            Component::Button {
                                custom_id: format!("{MARRY_UI_PREFIX}div_yes:{invoker_id}"),
                                label: pick(
                                    locale,
                                    "Confirm Divorce",
                                    "Boşanmayı Onayla",
                                    "Scheidung bestätigen",
                                )
                                .to_string(),
                                style: ButtonStyle::Danger,
                                disabled: false,
                                url: None,
                            },
                            Component::Button {
                                custom_id: format!("{MARRY_UI_PREFIX}div_no:{invoker_id}"),
                                label: pick(
                                    locale,
                                    "Cancel Divorce",
                                    "Boşanmayı İptal Et",
                                    "Scheidung abbrechen",
                                )
                                .to_string(),
                                style: ButtonStyle::Secondary,
                                disabled: false,
                                url: None,
                            },
                        ],
                    }];
                    respond(
                        client.as_ref(),
                        &interaction,
                        InteractionResponse {
                            kind: InteractionResponseType::ChannelMessageWithSource,
                            data: Some(InteractionResponseData {
                                embeds: vec![embed],
                                components,
                                flags: EPHEMERAL_FLAG,
                                ..Default::default()
                            }),
                        },
                    )
                    .await;
                }
                Ok(None) => {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "You are not currently married.",
                            "Şu anda evli değilsin.",
                            "Du bist derzeit nicht verheiratet.",
                        ),
                    )
                    .await;
                }
                Err(err) => {
                    error!(error = %err, "failed to load marriage for divorce");
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Could not check your marriage status right now.",
                            "Evlilik durumun şu anda kontrol edilemedi.",
                            "Dein Ehestatus konnte gerade nicht überprüft werden.",
                        ),
                    )
                    .await;
                }
            },
            _ => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Unknown `/marriage` subcommand.",
                        "Bilinmeyen `/marriage` alt komutu.",
                        "Unbekannter `/marriage`-Unterbefehl.",
                    ),
                )
                .await;
            }
        }
    }

    async fn handle_marriage_component(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        let locale = Locale::from_interaction(&interaction);
        let Some(data) = interaction.message_component_data() else {
            return;
        };
        let Some(rest) = data.custom_id.strip_prefix(MARRY_UI_PREFIX) else {
            return;
        };
        let (clicker_id, _, _) = helpers::invoker_info(&interaction);
        if clicker_id.is_empty() {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Could not identify user.",
                    "Kullanıcı belirlenemedi.",
                    "Benutzer konnte nicht identifiziert werden.",
                ),
            )
            .await;
            return;
        }

        if let Some(id_str) = rest.strip_prefix("acc:") {
            let Ok(proposal_id) = id_str.parse::<i64>() else {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Invalid proposal ID.",
                        "Geçersiz teklif kimliği.",
                        "Ungültige Antrags-ID.",
                    ),
                )
                .await;
                return;
            };
            match self
                .fun_repo
                .accept_proposal(proposal_id, &clicker_id)
                .await
            {
                Ok(record) => {
                    let ring_display = localize_ring(&record.ring, locale);
                    let embed = Embed {
                        title: pick(locale, "Just Married!", "Yeni Evli!", "Frisch verheiratet!")
                            .to_string(),
                        description: match locale {
                            Locale::En => format!(
                                "<@{}> and <@{}> are now married with a **{}**!",
                                record.user_a, record.user_b, record.ring
                            ),
                            Locale::Tr => format!(
                                "<@{}> ve <@{}> artık **{ring_display}** ile evli!",
                                record.user_a, record.user_b
                            ),
                            Locale::De => format!(
                                "<@{}> und <@{}> sind jetzt mit einem **{ring_display}** verheiratet!",
                                record.user_a, record.user_b
                            ),
                        },
                        color: Some(MARRIAGE_COLOR),
                        ..Default::default()
                    };
                    let components = disabled_proposal_buttons(proposal_id, locale);
                    respond(
                        client.as_ref(),
                        &interaction,
                        InteractionResponse {
                            kind: InteractionResponseType::UpdateMessage,
                            data: Some(InteractionResponseData {
                                embeds: vec![embed],
                                components,
                                ..Default::default()
                            }),
                        },
                    )
                    .await;
                }
                Err(err) => {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        &friendly_marriage_error(&err.to_string(), locale),
                    )
                    .await;
                }
            }
            return;
        }

        if let Some(id_str) = rest.strip_prefix("dec:") {
            let Ok(proposal_id) = id_str.parse::<i64>() else {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Invalid proposal ID.",
                        "Geçersiz teklif kimliği.",
                        "Ungültige Antrags-ID.",
                    ),
                )
                .await;
                return;
            };
            match self
                .fun_repo
                .decline_proposal(proposal_id, &clicker_id)
                .await
            {
                Ok(proposal) => {
                    let embed = Embed {
                        title: pick(
                            locale,
                            "Proposal Declined",
                            "Teklif Reddedildi",
                            "Antrag abgelehnt",
                        )
                        .to_string(),
                        description: match locale {
                            Locale::En => format!(
                                "The marriage proposal between <@{}> and <@{}> was declined.",
                                proposal.proposer_id, proposal.target_id
                            ),
                            Locale::Tr => format!(
                                "<@{}> ile <@{}> arasındaki evlilik teklifi reddedildi.",
                                proposal.proposer_id, proposal.target_id
                            ),
                            Locale::De => format!(
                                "Der Heiratsantrag zwischen <@{}> und <@{}> wurde abgelehnt.",
                                proposal.proposer_id, proposal.target_id
                            ),
                        },
                        color: Some(0x95A5A6),
                        ..Default::default()
                    };
                    let components = disabled_proposal_buttons(proposal_id, locale);
                    respond(
                        client.as_ref(),
                        &interaction,
                        InteractionResponse {
                            kind: InteractionResponseType::UpdateMessage,
                            data: Some(InteractionResponseData {
                                embeds: vec![embed],
                                components,
                                ..Default::default()
                            }),
                        },
                    )
                    .await;
                }
                Err(err) => {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        &friendly_marriage_error(&err.to_string(), locale),
                    )
                    .await;
                }
            }
            return;
        }

        if let Some(owner_id) = rest.strip_prefix("div_yes:") {
            if clicker_id != owner_id {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Only the user who started this divorce can confirm it.",
                        "Bu boşanmayı yalnızca başlatan kullanıcı onaylayabilir.",
                        "Nur der Benutzer, der diese Scheidung gestartet hat, kann sie bestätigen.",
                    ),
                )
                .await;
                return;
            }
            let components = disabled_divorce_buttons(owner_id, locale);
            match self.fun_repo.divorce(&clicker_id).await {
                Ok(Some(record)) => {
                    let partner = record.partner_of(&clicker_id);
                    let embed = Embed {
                        title: pick(
                            locale,
                            "Divorce Finalized",
                            "Boşanma Tamamlandı",
                            "Scheidung abgeschlossen",
                        )
                        .to_string(),
                        description: match locale {
                            Locale::En => format!(
                                "<@{clicker_id}> and <@{partner}> are no longer married."
                            ),
                            Locale::Tr => {
                                format!("<@{clicker_id}> ve <@{partner}> artık evli değil.")
                            }
                            Locale::De => format!(
                                "<@{clicker_id}> und <@{partner}> sind nicht mehr verheiratet."
                            ),
                        },
                        color: Some(0x95A5A6),
                        ..Default::default()
                    };
                    respond(
                        client.as_ref(),
                        &interaction,
                        InteractionResponse {
                            kind: InteractionResponseType::UpdateMessage,
                            data: Some(InteractionResponseData {
                                embeds: vec![embed],
                                components,
                                ..Default::default()
                            }),
                        },
                    )
                    .await;
                }
                Ok(None) => {
                    let embed = Embed {
                        title: pick(locale, "Marriage Status", "Evlilik Durumu", "Ehestatus")
                            .to_string(),
                        description: pick(
                            locale,
                            "You are not currently married.",
                            "Şu anda evli değilsin.",
                            "Du bist derzeit nicht verheiratet.",
                        )
                        .to_string(),
                        color: Some(self.default_embed_color),
                        ..Default::default()
                    };
                    respond(
                        client.as_ref(),
                        &interaction,
                        InteractionResponse {
                            kind: InteractionResponseType::UpdateMessage,
                            data: Some(InteractionResponseData {
                                embeds: vec![embed],
                                components,
                                ..Default::default()
                            }),
                        },
                    )
                    .await;
                }
                Err(err) => {
                    error!(error = %err, "failed to process divorce");
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Could not process divorce right now.",
                            "Boşanma işlemi şu anda gerçekleştirilemedi.",
                            "Die Scheidung konnte gerade nicht verarbeitet werden.",
                        ),
                    )
                    .await;
                }
            }
            return;
        }

        if let Some(owner_id) = rest.strip_prefix("div_no:") {
            if clicker_id != owner_id {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Only the user who started this divorce can cancel it.",
                        "Bu boşanmayı yalnızca başlatan kullanıcı iptal edebilir.",
                        "Nur der Benutzer, der diese Scheidung gestartet hat, kann sie abbrechen.",
                    ),
                )
                .await;
                return;
            }
            let embed = Embed {
                title: pick(
                    locale,
                    "Divorce Cancelled",
                    "Boşanma İptal Edildi",
                    "Scheidung abgebrochen",
                )
                .to_string(),
                description: pick(
                    locale,
                    "Your marriage remains intact.",
                    "Evliliğin devam ediyor.",
                    "Deine Ehe bleibt bestehen.",
                )
                .to_string(),
                color: Some(MARRIAGE_COLOR),
                ..Default::default()
            };
            respond(
                client.as_ref(),
                &interaction,
                InteractionResponse {
                    kind: InteractionResponseType::UpdateMessage,
                    data: Some(InteractionResponseData {
                        embeds: vec![embed],
                        components: disabled_divorce_buttons(owner_id, locale),
                        ..Default::default()
                    }),
                },
            )
            .await;
        }
    }

    async fn handle_profile(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let locale = Locale::from_interaction(&interaction);
        let Some(data) = interaction.application_command_data() else {
            return;
        };
        let (invoker_id, invoker_name, invoker_avatar) = helpers::invoker_info(&interaction);
        let target_id = data.get_user_id("user").unwrap_or(&invoker_id);
        if target_id.is_empty() {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Could not identify user.",
                    "Kullanıcı belirlenemedi.",
                    "Benutzer konnte nicht identifiziert werden.",
                ),
            )
            .await;
            return;
        }
        let target_name = target_display_name(data, target_id, &invoker_id, &invoker_name);
        let target_avatar = target_avatar_url(data, target_id, &invoker_id, &invoker_avatar);

        let (summary, marriage, family, game_stats) = match tokio::try_join!(
            self.fun_repo.get_user_interaction_summary(target_id),
            self.fun_repo.get_marriage(target_id),
            self.fun_repo.get_family(target_id),
            self.fun_repo.get_all_game_stats(target_id),
        ) {
            Ok(res) => res,
            Err(err) => {
                error!(error = %err, "failed to load profile");
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Could not load profile right now.",
                        "Profil şu anda yüklenemedi.",
                        "Das Profil konnte gerade nicht geladen werden.",
                    ),
                )
                .await;
                return;
            }
        };

        let none_yet = pick(locale, "None yet", "Henüz yok", "Noch keine");
        let fav_text = summary
            .favorite_action
            .as_ref()
            .map(|(a, c)| format!("`{a}` ({c})"))
            .unwrap_or_else(|| none_yet.to_string());
        let top_partner_text = summary
            .top_partner
            .as_ref()
            .map(|(p, c)| format!("<@{p}> ({c})"))
            .unwrap_or_else(|| none_yet.to_string());

        let marriage_text = match &marriage {
            Some(m) => {
                let (days, hours) = duration_days_hours(m.married_at_ms);
                let ring_display = localize_ring(&m.ring, locale);
                match locale {
                    Locale::En => format!(
                        "<@{}> • {} ({days}d {hours}h)",
                        m.partner_of(target_id),
                        m.ring
                    ),
                    Locale::Tr => format!(
                        "<@{}> • {ring_display} ({days}g {hours}sa)",
                        m.partner_of(target_id)
                    ),
                    Locale::De => format!(
                        "<@{}> • {ring_display} ({days}T {hours}Std)",
                        m.partner_of(target_id)
                    ),
                }
            }
            None => pick(locale, "Currently single", "Şu anda bekâr", "Derzeit ledig").to_string(),
        };

        let family_text = format_family_loc(&family, locale);

        let total_wins: i64 = game_stats.iter().map(|s| s.wins).sum();
        let total_losses: i64 = game_stats.iter().map(|s| s.losses).sum();
        let total_draws: i64 = game_stats.iter().map(|s| s.draws).sum();
        let roulette_points = game_stats
            .iter()
            .find(|s| s.game == "roulette")
            .map(|s| s.points)
            .unwrap_or(0);

        let badges = compute_badges(&summary, marriage.as_ref(), &family, &game_stats);
        let badges_text = if badges.is_empty() {
            none_yet.to_string()
        } else {
            badges
                .into_iter()
                .map(|b| localize_badge(b, locale))
                .collect::<Vec<_>>()
                .join(" • ")
        };

        let embed = Embed {
            title: match locale {
                Locale::En => format!("{target_name}'s Profile"),
                Locale::Tr => format!("{target_name} Profili"),
                Locale::De => format!("Profil von {target_name}"),
            },
            color: Some(self.default_embed_color),
            thumbnail: target_avatar.map(|url| EmbedThumbnail { url }),
            fields: vec![
                EmbedField {
                    name: pick(locale, "Interactions", "Etkileşimler", "Interaktionen")
                        .to_string(),
                    value: match locale {
                        Locale::En => format!(
                            "Given: **{}** • Received: **{}**",
                            summary.total_given, summary.total_received
                        ),
                        Locale::Tr => format!(
                            "Verilen: **{}** • Alınan: **{}**",
                            summary.total_given, summary.total_received
                        ),
                        Locale::De => format!(
                            "Gegeben: **{}** • Erhalten: **{}**",
                            summary.total_given, summary.total_received
                        ),
                    },
                    inline: true,
                },
                EmbedField {
                    name: pick(
                        locale,
                        "Favorite Reaction",
                        "Favori Tepki",
                        "Lieblingsreaktion",
                    )
                    .to_string(),
                    value: fav_text,
                    inline: true,
                },
                EmbedField {
                    name: pick(locale, "Top Partner", "En İyi Partner", "Top-Partner").to_string(),
                    value: top_partner_text,
                    inline: true,
                },
                EmbedField {
                    name: pick(locale, "Marriage", "Evlilik", "Ehe").to_string(),
                    value: marriage_text,
                    inline: false,
                },
                EmbedField {
                    name: pick(locale, "Family", "Aile", "Familie").to_string(),
                    value: family_text,
                    inline: false,
                },
                EmbedField {
                    name: pick(locale, "Game Stats", "Oyun İstatistikleri", "Spielstatistiken")
                        .to_string(),
                    value: match locale {
                        Locale::En => format!(
                            "**{total_wins}W / {total_losses}L / {total_draws}D** • Roulette Points: **{roulette_points}**"
                        ),
                        Locale::Tr => format!(
                            "**{total_wins}G / {total_losses}M / {total_draws}B** • Rulet Puanı: **{roulette_points}**"
                        ),
                        Locale::De => format!(
                            "**{total_wins}S / {total_losses}N / {total_draws}U** • Roulette-Punkte: **{roulette_points}**"
                        ),
                    },
                    inline: false,
                },
                EmbedField {
                    name: pick(locale, "Badges", "Rozetler", "Abzeichen").to_string(),
                    value: badges_text,
                    inline: false,
                },
            ],
            ..Default::default()
        };

        respond_embed(client.as_ref(), &interaction, embed, 0).await;
    }

    async fn handle_vibe(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let locale = Locale::from_interaction(&interaction);
        let Some(data) = interaction.application_command_data() else {
            return;
        };
        let (invoker_id, invoker_name, invoker_avatar) = helpers::invoker_info(&interaction);
        let target_id = data.get_user_id("user").unwrap_or(&invoker_id);
        if target_id.is_empty() {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Could not identify user.",
                    "Kullanıcı belirlenemedi.",
                    "Benutzer konnte nicht identifiziert werden.",
                ),
            )
            .await;
            return;
        }
        let target_name = target_display_name(data, target_id, &invoker_id, &invoker_name);
        let target_avatar = target_avatar_url(data, target_id, &invoker_id, &invoker_avatar);
        let date_utc = Utc::now().format("%Y-%m-%d").to_string();
        let vibe = compute_daily_vibe(target_id, &date_utc);
        let mood = localize_vibe_mood(vibe.mood_title, locale);
        let reading = localize_vibe_reading(vibe.mood_title, vibe.reading, locale);
        let color_name = localize_vibe_color(vibe.color_name, locale);

        let embed = Embed {
            title: match locale {
                Locale::En => format!("{target_name}'s Daily Vibe — {mood}"),
                Locale::Tr => format!("{target_name} Günlük Enerji — {mood}"),
                Locale::De => format!("Tages-Vibe von {target_name} — {mood}"),
            },
            description: format!("{} **{}%**\n\n{}", vibe.bar, vibe.score, reading),
            color: Some(vibe.color_hex),
            thumbnail: target_avatar.map(|url| EmbedThumbnail { url }),
            fields: vec![
                EmbedField {
                    name: pick(locale, "Aura Color", "Aura Rengi", "Aurafarbe").to_string(),
                    value: format!("{color_name} (`#{:06X}`)", vibe.color_hex),
                    inline: true,
                },
                EmbedField {
                    name: pick(locale, "Date (UTC)", "Tarih (UTC)", "Datum (UTC)").to_string(),
                    value: vibe.date_utc,
                    inline: true,
                },
            ],
            ..Default::default()
        };

        respond_embed(client.as_ref(), &interaction, embed, 0).await;
    }
}

pub fn compute_badges(
    summary: &UserInteractionSummary,
    marriage: Option<&MarriageRecord>,
    family: &FamilyInfo,
    game_stats: &[GameStats],
) -> Vec<&'static str> {
    let mut badges = Vec::new();

    let affection_given: i64 = summary
        .given_by_action
        .iter()
        .filter(|(action, _)| AFFECTION_ACTIONS.contains(&action.as_str()))
        .map(|(_, count)| *count)
        .sum();
    if affection_given >= 5 {
        badges.push("Heartwarmer");
    }

    let combat_given: i64 = summary
        .given_by_action
        .iter()
        .filter(|(action, _)| COMBAT_ACTIONS.contains(&action.as_str()))
        .map(|(_, count)| *count)
        .sum();
    if combat_given >= 5 {
        badges.push("Chaos Agent");
    }

    if marriage.is_some() {
        badges.push("Soulbound");
    }

    if !family.parents.is_empty() || !family.children.is_empty() {
        badges.push("Family Tree");
    }

    let roulette_points = game_stats
        .iter()
        .find(|s| s.game == "roulette")
        .map(|s| s.points)
        .unwrap_or(0);
    if roulette_points >= 200 {
        badges.push("High Roller");
    }

    let total_wins: i64 = game_stats.iter().map(|s| s.wins).sum();
    if total_wins >= 5 {
        badges.push("Game Master");
    }

    if summary.total_given + summary.total_received >= 20 {
        badges.push("Social Butterfly");
    }

    badges
}

pub fn register_social(router: &Router, svc: Arc<SocialService>) {
    let ring_choices: Vec<CommandChoice> = RING_CHOICES
        .iter()
        .map(|r| CommandChoice {
            name: (*r).to_string(),
            value: (*r).to_string(),
            ..Default::default()
        })
        .collect();

    let marriage_def = CommandDef {
        name: "marriage".to_string(),
        description: "Propose, check marriage status, or divorce.".to_string(),
        description_localizations: tr_de_loc(
            "Evlilik teklif et, evlilik durumunu kontrol et veya boşan.",
            "Mach einen Antrag, prüfe deinen Ehestatus oder lass dich scheiden.",
        ),
        kind: CommandKind::ChatInput,
        dm_permission: Some(true),
        contexts: Some(helpers::all_contexts()),
        integration_types: Some(helpers::all_installations()),
        options: vec![
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "propose".to_string(),
                description: "Propose marriage to another user.".to_string(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::User,
                        name: "user".to_string(),
                        description: "The user you want to propose to.".to_string(),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "ring".to_string(),
                        description: "Choose a ring (default: Gold Ring).".to_string(),
                        required: false,
                        choices: ring_choices,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "status".to_string(),
                description: "View someone's current marriage status.".to_string(),
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::User,
                    name: "user".to_string(),
                    description: "User to inspect (defaults to you).".to_string(),
                    required: false,
                    ..Default::default()
                }],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "divorce".to_string(),
                description: "End your current marriage.".to_string(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let s = svc.clone();
    router.register_command(marriage_def, 0, move |client, interaction| {
        let s = s.clone();
        Box::pin(async move {
            s.handle_marriage(client, interaction).await;
        })
    });

    let s = svc.clone();
    router.register_component_with_perm(MARRY_UI_PREFIX, 0, false, move |client, interaction| {
        let s = s.clone();
        Box::pin(async move {
            s.handle_marriage_component(client, interaction).await;
        })
    });

    let profile_def = CommandDef {
        name: "profile".to_string(),
        description: "View a user's global social & game profile.".to_string(),
        description_localizations: tr_de_loc(
            "Bir kullanıcının genel sosyal ve oyun profilini görüntüle.",
            "Zeige das öffentliche Sozial- und Spieleprofil eines Benutzers.",
        ),
        kind: CommandKind::ChatInput,
        dm_permission: Some(true),
        contexts: Some(helpers::all_contexts()),
        integration_types: Some(helpers::all_installations()),
        options: vec![CommandOptionDef {
            kind: CommandOptionType::User,
            name: "user".to_string(),
            description: "User to inspect (defaults to you).".to_string(),
            required: false,
            ..Default::default()
        }],
        ..Default::default()
    };

    let s = svc.clone();
    router.register_command(profile_def, 0, move |client, interaction| {
        let s = s.clone();
        Box::pin(async move {
            s.handle_profile(client, interaction).await;
        })
    });

    let vibe_def = CommandDef {
        name: "vibe".to_string(),
        description: "Check today's deterministic daily vibe check.".to_string(),
        description_localizations: tr_de_loc(
            "Bugünün günlük enerji/vibe kontrolünü yap.",
            "Mach den heutigen täglichen Vibe-Check.",
        ),
        kind: CommandKind::ChatInput,
        dm_permission: Some(true),
        contexts: Some(helpers::all_contexts()),
        integration_types: Some(helpers::all_installations()),
        options: vec![CommandOptionDef {
            kind: CommandOptionType::User,
            name: "user".to_string(),
            description: "User to check (defaults to you).".to_string(),
            required: false,
            ..Default::default()
        }],
        ..Default::default()
    };

    let s = svc;
    router.register_command(vibe_def, 0, move |client, interaction| {
        let s = s.clone();
        Box::pin(async move {
            s.handle_vibe(client, interaction).await;
        })
    });
}

fn duration_days_hours(married_at_ms: i64) -> (i64, i64) {
    let elapsed_secs = (Utc::now().timestamp_millis() - married_at_ms).max(0) / 1000;
    let days = elapsed_secs / 86_400;
    let hours = (elapsed_secs % 86_400) / 3_600;
    (days, hours)
}

fn format_family_line(label: &str, entries: &[(String, i64)], max_len: usize, locale: Locale) -> String {
    let prefix = format!("{label} ({}): ", entries.len());
    let mut out = prefix.clone();
    for (idx, (id, _)) in entries.iter().enumerate() {
        let sep = if idx == 0 { "" } else { ", " };
        let mention = format!("<@{id}>");
        let remaining = entries.len() - idx;
        let suffix_after_this = if remaining > 1 {
            match locale {
                Locale::En => format!(" ...and {} more", remaining - 1),
                Locale::Tr => format!(" ...ve {} kişi daha", remaining - 1),
                Locale::De => format!(" ...und {} weitere", remaining - 1),
            }
        } else {
            String::new()
        };
        if out.len() + sep.len() + mention.len() + suffix_after_this.len() > max_len {
            let more_text = match locale {
                Locale::En => format!("...and {remaining} more"),
                Locale::Tr => format!("...ve {remaining} kişi daha"),
                Locale::De => format!("...und {remaining} weitere"),
            };
            let overflow = if idx == 0 {
                more_text
            } else {
                format!(" {more_text}")
            };
            out.push_str(&overflow);
            break;
        }
        out.push_str(sep);
        out.push_str(&mention);
    }
    out
}

fn format_family_loc(family: &FamilyInfo, locale: Locale) -> String {
    if family.parents.is_empty() && family.children.is_empty() {
        return pick(
            locale,
            "No family members yet",
            "Henüz aile üyesi yok",
            "Noch keine Familienmitglieder",
        )
        .to_string();
    }
    let both = !family.parents.is_empty() && !family.children.is_empty();
    let per_line_max = if both { 500 } else { 1000 };
    let mut lines = Vec::new();
    if !family.parents.is_empty() {
        lines.push(format_family_line(
            pick(locale, "Parents", "Ebeveynler", "Eltern"),
            &family.parents,
            per_line_max,
            locale,
        ));
    }
    if !family.children.is_empty() {
        lines.push(format_family_line(
            pick(locale, "Children", "Çocuklar", "Kinder"),
            &family.children,
            per_line_max,
            locale,
        ));
    }
    lines.join("\n")
}

fn localize_badge<'a>(badge: &'a str, locale: Locale) -> &'a str {
    if locale == Locale::En {
        return badge;
    }
    match badge {
        "Heartwarmer" => pick(locale, badge, "Kalp Isıtıcı", "Herzenswärmer"),
        "Chaos Agent" => pick(locale, badge, "Kaos Ajanı", "Chaos-Agent"),
        "Soulbound" => pick(locale, badge, "Ruh Bağlı", "Seelenverbunden"),
        "Family Tree" => pick(locale, badge, "Aile Ağacı", "Stammbaum"),
        "High Roller" => pick(locale, badge, "Yüksek Oynayan", "High Roller"),
        "Game Master" => pick(locale, badge, "Oyun Ustası", "Spielmeister"),
        "Social Butterfly" => pick(locale, badge, "Sosyal Kelebek", "Geselliger Mensch"),
        _ => badge,
    }
}

fn localize_ring<'a>(ring: &'a str, locale: Locale) -> &'a str {
    if locale == Locale::En {
        return ring;
    }
    match ring {
        "Diamond Ring" => pick(locale, ring, "Pırlanta Yüzük", "Diamantring"),
        "Gold Ring" => pick(locale, ring, "Altın Yüzük", "Goldring"),
        "Rose Gold Ring" => pick(locale, ring, "Rose Altın Yüzük", "Roségoldring"),
        "Obsidian Band" => pick(locale, ring, "Obsidyen Alyans", "Obsidian-Ring"),
        "Cookie Ring" => pick(locale, ring, "Kurabiye Yüzük", "Keks-Ring"),
        _ => ring,
    }
}

fn localize_vibe_color<'a>(color_name: &'a str, locale: Locale) -> &'a str {
    if locale == Locale::En {
        return color_name;
    }
    match color_name {
        "Solar Gold" => pick(locale, color_name, "Güneş Altını", "Sonnengold"),
        "Electric Cyan" => pick(locale, color_name, "Elektrik Camgöbeği", "Elektrisches Cyan"),
        "Sakura Pink" => pick(locale, color_name, "Sakura Pembesi", "Sakura-Rosa"),
        "Royal Violet" => pick(locale, color_name, "Kraliyet Moru", "Königsviolett"),
        "Mint Glow" => pick(locale, color_name, "Nane Işıltısı", "Minzglanz"),
        "Ember Coral" => pick(locale, color_name, "Kor Mercan", "Glutkoralle"),
        "Midnight Indigo" => pick(locale, color_name, "Gece Çiviti", "Mitternachtsindigo"),
        "Amber Honey" => pick(locale, color_name, "Kehribar Bal", "Bernsteinhonig"),
        "Arctic Ice" => pick(locale, color_name, "Arktik Buz", "Arktiseis"),
        "Emerald Spark" => pick(locale, color_name, "Zümrüt Kıvılcım", "Smaragdfunke"),
        "Velvet Plum" => pick(locale, color_name, "Kadife Erik", "Samtpflaume"),
        "Peach Fizz" => pick(locale, color_name, "Şeftali Köpüğü", "Pfirsichsprudel"),
        _ => color_name,
    }
}

fn localize_vibe_mood<'a>(mood: &'a str, locale: Locale) -> &'a str {
    if locale == Locale::En {
        return mood;
    }
    match mood {
        "Low-Battery Gremlin" => pick(locale, mood, "Düşük Pil Gremlini", "Energiespar-Gremlin"),
        "Chaotic Drizzle" => pick(locale, mood, "Kaotik Çisenti", "Chaotischer Nieselregen"),
        "Nap Enthusiast" => pick(locale, mood, "Şekerleme Meraklısı", "Nickerchen-Fan"),
        "Steady Cruiser" => pick(locale, mood, "Dengeli Yolcu", "Ruhiger Fahrer"),
        "Cozy Wavelength" => pick(locale, mood, "Rahat Frekans", "Gemütliche Wellenlänge"),
        "Curious Spark" => pick(locale, mood, "Meraklı Kıvılcım", "Neugieriger Funke"),
        "Main-Character Energy" => pick(locale, mood, "Başrol Enerjisi", "Hauptcharakter-Energie"),
        "Golden Aura" => pick(locale, mood, "Altın Aura", "Goldene Aura"),
        "Unstoppable Momentum" => pick(locale, mood, "Durdurulamaz İvme", "Unaufhaltsamer Schwung"),
        _ => mood,
    }
}

fn localize_vibe_reading<'a>(mood: &str, en_reading: &'a str, locale: Locale) -> &'a str {
    if locale == Locale::En {
        return en_reading;
    }
    match mood {
        "Low-Battery Gremlin" => pick(
            locale,
            en_reading,
            "Bugün tam battaniye, atıştırmalık ve gelen kutusunu görmezden gelme günü.",
            "Heute ist eindeutig ein Decke-Snacks-und-Posteingang-ignorieren-Tag.",
        ),
        "Chaotic Drizzle" => pick(
            locale,
            en_reading,
            "Küçük aksilikler sana komplo kuruyor, buzlu kahveyle güçlü karşılık ver.",
            "Kleine Pannen verschwören sich gegen dich — kontere mit Eiskaffee.",
        ),
        "Nap Enthusiast" => pick(
            locale,
            en_reading,
            "Auran 'salt okunur mod' diyor. Sadece gerçek kurabiye düşüren görevleri yap.",
            "Deine Aura sagt ‚Nur-Lese-Modus‘. Mach nur Quests, die echte Kekse droppen.",
        ),
        "Steady Cruiser" => pick(
            locale,
            en_reading,
            "Sinyalin temiz ve dengeli. Can sıkan bir işi bitirip övünmek için harika bir gün.",
            "Dein Signal ist klar und ausgeglichen. Super Tag, um eine nervige Aufgabe abzuhaken.",
        ),
        "Cozy Wavelength" => pick(
            locale,
            en_reading,
            "Güvenilir yan görev enerjisi yayıyorsun — iyi mizah, keskin zamanlama, sıfır drama.",
            "Du strahlst verlässliche Nebenquest-Energie aus — guter Humor, gutes Timing, kein Drama.",
        ),
        "Curious Spark" => pick(
            locale,
            en_reading,
            "Sohbetinde tuhaf derecede tatlı bir şey belirmek üzere. Tepki memlerini hazır tut.",
            "Etwas unerwartet Schönes taucht gleich in deinem Chat auf. Halte deine Memes bereit.",
        ),
        "Main-Character Energy" => pick(
            locale,
            en_reading,
            "Evren bugün aux kablosunu sana verdi. Bir sonraki fikrin tam isabet olacak.",
            "Das Universum hat dir heute das Aux-Kabel gegeben. Dein nächster Pitch sitzt.",
        ),
        "Golden Aura" => pick(
            locale,
            en_reading,
            "Zirve çekicilik ve keskin içgüdüler. Bir otomatla tartışmayı bile kazanabilirsin.",
            "Maximales Charisma und scharfer Instinkt. Du könntest einen Streit mit einem Automaten gewinnen.",
        ),
        "Unstoppable Momentum" => pick(
            locale,
            en_reading,
            "Yüksek şans, net odak ve kusursuz zamanlama. Bu enerjiyi cesur bir şeye harca.",
            "Viel Glück, klarer Fokus und perfektes Timing. Nutze diesen Schub für etwas Mutiges.",
        ),
        _ => en_reading,
    }
}

fn target_display_name(
    data: &ApplicationCommandData,
    target_id: &str,
    invoker_id: &str,
    invoker_name: &str,
) -> String {
    if target_id == invoker_id {
        return invoker_name.to_string();
    }
    data.get_resolved_user(target_id)
        .map(|u| {
            if !u.global_name.trim().is_empty() {
                u.global_name.trim().to_string()
            } else if !u.username.trim().is_empty() {
                u.username.trim().to_string()
            } else {
                "User".to_string()
            }
        })
        .unwrap_or_else(|| "User".to_string())
}

fn target_avatar_url(
    data: &ApplicationCommandData,
    target_id: &str,
    invoker_id: &str,
    invoker_avatar: &str,
) -> Option<String> {
    let url = if target_id == invoker_id {
        invoker_avatar.to_string()
    } else {
        data.get_resolved_user(target_id)
            .map(|u| u.avatar_url.clone())
            .unwrap_or_default()
    };
    if url.trim().is_empty() {
        None
    } else {
        Some(url)
    }
}

fn disabled_proposal_buttons(proposal_id: i64, locale: Locale) -> Vec<ActionRow> {
    vec![ActionRow {
        components: vec![
            Component::Button {
                custom_id: format!("{MARRY_UI_PREFIX}acc:{proposal_id}"),
                label: pick(locale, "Accept", "Kabul Et", "Annehmen").to_string(),
                style: ButtonStyle::Success,
                disabled: true,
                url: None,
            },
            Component::Button {
                custom_id: format!("{MARRY_UI_PREFIX}dec:{proposal_id}"),
                label: pick(locale, "Decline", "Reddet", "Ablehnen").to_string(),
                style: ButtonStyle::Danger,
                disabled: true,
                url: None,
            },
        ],
    }]
}

fn disabled_divorce_buttons(owner_id: &str, locale: Locale) -> Vec<ActionRow> {
    vec![ActionRow {
        components: vec![
            Component::Button {
                custom_id: format!("{MARRY_UI_PREFIX}div_yes:{owner_id}"),
                label: pick(
                    locale,
                    "Confirm Divorce",
                    "Boşanmayı Onayla",
                    "Scheidung bestätigen",
                )
                .to_string(),
                style: ButtonStyle::Danger,
                disabled: true,
                url: None,
            },
            Component::Button {
                custom_id: format!("{MARRY_UI_PREFIX}div_no:{owner_id}"),
                label: pick(
                    locale,
                    "Cancel Divorce",
                    "Boşanmayı İptal Et",
                    "Scheidung abbrechen",
                )
                .to_string(),
                style: ButtonStyle::Secondary,
                disabled: true,
                url: None,
            },
        ],
    }]
}

fn friendly_marriage_error(msg: &str, locale: Locale) -> String {
    if msg.contains("proposer is already married") {
        pick(
            locale,
            "You are already married!",
            "Zaten evlisin!",
            "Du bist bereits verheiratet!",
        )
        .to_string()
    } else if msg.contains("target is already married") {
        pick(
            locale,
            "That user is already married!",
            "Bu kullanıcı zaten evli!",
            "Dieser Benutzer ist bereits verheiratet!",
        )
        .to_string()
    } else if msg.contains("only the target may accept") {
        pick(
            locale,
            "Only the person who was proposed to can accept this proposal.",
            "Bu teklifi yalnızca teklif edilen kişi kabul edebilir.",
            "Nur die Person, der der Antrag gemacht wurde, kann ihn annehmen.",
        )
        .to_string()
    } else if msg.contains("only the proposer or target may decline") {
        pick(
            locale,
            "Only the proposer or target can decline this proposal.",
            "Bu teklifi yalnızca teklif eden veya edilen kişi reddedebilir.",
            "Nur der Antragsteller oder das Ziel kann diesen Antrag ablehnen.",
        )
        .to_string()
    } else if msg.contains("proposal is already") {
        pick(
            locale,
            "This proposal has already been answered.",
            "Bu teklif zaten yanıtlandı.",
            "Dieser Antrag wurde bereits beantwortet.",
        )
        .to_string()
    } else if msg.contains("proposal not found") {
        pick(
            locale,
            "That marriage proposal could not be found.",
            "Bu evlilik teklifi bulunamadı.",
            "Dieser Heiratsantrag konnte nicht gefunden werden.",
        )
        .to_string()
    } else {
        pick(
            locale,
            "Could not complete that marriage action right now.",
            "Bu evlilik işlemi şu anda tamamlanamadı.",
            "Diese Eheaktion konnte gerade nicht abgeschlossen werden.",
        )
        .to_string()
    }
}

async fn respond(client: &dyn DiscordClient, interaction: &Interaction, resp: InteractionResponse) {
    if let Err(err) = client.interaction_respond(interaction, resp).await {
        error!(error = %err, "failed to send social interaction response");
    }
}

async fn respond_embed(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    embed: Embed,
    flags: u64,
) {
    respond(
        client,
        interaction,
        InteractionResponse {
            kind: InteractionResponseType::ChannelMessageWithSource,
            data: Some(InteractionResponseData {
                embeds: vec![embed],
                flags,
                ..Default::default()
            }),
        },
    )
    .await;
}
