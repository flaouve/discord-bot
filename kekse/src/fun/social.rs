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
use crate::i18n::tr_de_loc;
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
        let Some(data) = interaction.application_command_data() else {
            return;
        };
        let Some((sub, sub_opts)) = data.subcommand() else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "Please choose a `/marriage` subcommand.",
            )
            .await;
            return;
        };

        let (invoker_id, invoker_name, invoker_avatar) = helpers::invoker_info(&interaction);
        if invoker_id.is_empty() {
            reply_ephemeral(client.as_ref(), &interaction, "Could not identify user.").await;
            return;
        }

        match sub {
            "propose" => {
                let Some(target_id) = ApplicationCommandData::get_sub_user_id(sub_opts, "user")
                else {
                    reply_ephemeral(client.as_ref(), &interaction, "Please pick a user.").await;
                    return;
                };
                if target_id == invoker_id {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        "You can't propose to yourself!",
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
                        "Bots can't get married — try proposing to a human!",
                    )
                    .await;
                    return;
                }
                let ring = ApplicationCommandData::get_sub_string(sub_opts, "ring")
                    .map(str::trim)
                    .filter(|r| !r.is_empty())
                    .unwrap_or(DEFAULT_RING);

                match self
                    .fun_repo
                    .create_proposal(&invoker_id, target_id, ring)
                    .await
                {
                    Ok(proposal) => {
                        let embed = Embed {
                            title: "Marriage Proposal".to_string(),
                            description: format!(
                                "<@{invoker_id}> is proposing to <@{target_id}> with a **{ring}**!\n\nWill you accept?"
                            ),
                            color: Some(MARRIAGE_COLOR),
                            thumbnail: if invoker_avatar.is_empty() {
                                None
                            } else {
                                Some(EmbedThumbnail {
                                    url: invoker_avatar,
                                })
                            },
                            footer: Some(EmbedFooter {
                                text: format!("Proposed by {invoker_name}"),
                                ..Default::default()
                            }),
                            ..Default::default()
                        };
                        let components = vec![ActionRow {
                            components: vec![
                                Component::Button {
                                    custom_id: format!("{MARRY_UI_PREFIX}acc:{}", proposal.id),
                                    label: "Accept".to_string(),
                                    style: ButtonStyle::Success,
                                    disabled: false,
                                    url: None,
                                },
                                Component::Button {
                                    custom_id: format!("{MARRY_UI_PREFIX}dec:{}", proposal.id),
                                    label: "Decline".to_string(),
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
                            &friendly_marriage_error(&err.to_string()),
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
                            title: "Marriage Status".to_string(),
                            description: format!("<@{target_id}> is married to <@{partner}>!"),
                            color: Some(MARRIAGE_COLOR),
                            fields: vec![
                                EmbedField {
                                    name: "Ring".to_string(),
                                    value: record.ring,
                                    inline: true,
                                },
                                EmbedField {
                                    name: "Together For".to_string(),
                                    value: format!("{days} days, {hours} hours"),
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
                            title: "Marriage Status".to_string(),
                            description: format!("<@{target_id}> — Currently single"),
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
                            "Could not load marriage status right now.",
                        )
                        .await;
                    }
                }
            }
            "divorce" => match self.fun_repo.get_marriage(&invoker_id).await {
                Ok(Some(record)) => {
                    let partner = record.partner_of(&invoker_id);
                    let embed = Embed {
                        title: "Confirm Divorce".to_string(),
                        description: format!(
                            "Are you sure you want to divorce <@{partner}>? This will end your marriage immediately."
                        ),
                        color: Some(0xED4245),
                        ..Default::default()
                    };
                    let components = vec![ActionRow {
                        components: vec![
                            Component::Button {
                                custom_id: format!("{MARRY_UI_PREFIX}div_yes:{invoker_id}"),
                                label: "Confirm Divorce".to_string(),
                                style: ButtonStyle::Danger,
                                disabled: false,
                                url: None,
                            },
                            Component::Button {
                                custom_id: format!("{MARRY_UI_PREFIX}div_no:{invoker_id}"),
                                label: "Cancel Divorce".to_string(),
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
                        "You are not currently married.",
                    )
                    .await;
                }
                Err(err) => {
                    error!(error = %err, "failed to load marriage for divorce");
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        "Could not check your marriage status right now.",
                    )
                    .await;
                }
            },
            _ => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    "Unknown `/marriage` subcommand.",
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
        let Some(data) = interaction.message_component_data() else {
            return;
        };
        let Some(rest) = data.custom_id.strip_prefix(MARRY_UI_PREFIX) else {
            return;
        };
        let (clicker_id, _, _) = helpers::invoker_info(&interaction);
        if clicker_id.is_empty() {
            reply_ephemeral(client.as_ref(), &interaction, "Could not identify user.").await;
            return;
        }

        if let Some(id_str) = rest.strip_prefix("acc:") {
            let Ok(proposal_id) = id_str.parse::<i64>() else {
                reply_ephemeral(client.as_ref(), &interaction, "Invalid proposal ID.").await;
                return;
            };
            match self
                .fun_repo
                .accept_proposal(proposal_id, &clicker_id)
                .await
            {
                Ok(record) => {
                    let embed = Embed {
                        title: "Just Married!".to_string(),
                        description: format!(
                            "<@{}> and <@{}> are now married with a **{}**!",
                            record.user_a, record.user_b, record.ring
                        ),
                        color: Some(MARRIAGE_COLOR),
                        ..Default::default()
                    };
                    let components = disabled_proposal_buttons(proposal_id);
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
                        &friendly_marriage_error(&err.to_string()),
                    )
                    .await;
                }
            }
            return;
        }

        if let Some(id_str) = rest.strip_prefix("dec:") {
            let Ok(proposal_id) = id_str.parse::<i64>() else {
                reply_ephemeral(client.as_ref(), &interaction, "Invalid proposal ID.").await;
                return;
            };
            match self
                .fun_repo
                .decline_proposal(proposal_id, &clicker_id)
                .await
            {
                Ok(proposal) => {
                    let embed = Embed {
                        title: "Proposal Declined".to_string(),
                        description: format!(
                            "The marriage proposal between <@{}> and <@{}> was declined.",
                            proposal.proposer_id, proposal.target_id
                        ),
                        color: Some(0x95A5A6),
                        ..Default::default()
                    };
                    let components = disabled_proposal_buttons(proposal_id);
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
                        &friendly_marriage_error(&err.to_string()),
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
                    "Only the user who started this divorce can confirm it.",
                )
                .await;
                return;
            }
            let components = disabled_divorce_buttons(owner_id);
            match self.fun_repo.divorce(&clicker_id).await {
                Ok(Some(record)) => {
                    let partner = record.partner_of(&clicker_id);
                    let embed = Embed {
                        title: "Divorce Finalized".to_string(),
                        description: format!(
                            "<@{clicker_id}> and <@{partner}> are no longer married."
                        ),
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
                        title: "Marriage Status".to_string(),
                        description: "You are not currently married.".to_string(),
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
                        "Could not process divorce right now.",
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
                    "Only the user who started this divorce can cancel it.",
                )
                .await;
                return;
            }
            let embed = Embed {
                title: "Divorce Cancelled".to_string(),
                description: "Your marriage remains intact.".to_string(),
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
                        components: disabled_divorce_buttons(owner_id),
                        ..Default::default()
                    }),
                },
            )
            .await;
        }
    }

    async fn handle_profile(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let Some(data) = interaction.application_command_data() else {
            return;
        };
        let (invoker_id, invoker_name, invoker_avatar) = helpers::invoker_info(&interaction);
        let target_id = data.get_user_id("user").unwrap_or(&invoker_id);
        if target_id.is_empty() {
            reply_ephemeral(client.as_ref(), &interaction, "Could not identify user.").await;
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
                    "Could not load profile right now.",
                )
                .await;
                return;
            }
        };

        let fav_text = summary
            .favorite_action
            .as_ref()
            .map(|(a, c)| format!("`{a}` ({c})"))
            .unwrap_or_else(|| "None yet".to_string());
        let top_partner_text = summary
            .top_partner
            .as_ref()
            .map(|(p, c)| format!("<@{p}> ({c})"))
            .unwrap_or_else(|| "None yet".to_string());

        let marriage_text = match &marriage {
            Some(m) => {
                let (days, hours) = duration_days_hours(m.married_at_ms);
                format!(
                    "<@{}> • {} ({days}d {hours}h)",
                    m.partner_of(target_id),
                    m.ring
                )
            }
            None => "Currently single".to_string(),
        };

        let family_text = format_family(&family);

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
            "None yet".to_string()
        } else {
            badges.join(" • ")
        };

        let embed = Embed {
            title: format!("{target_name}'s Profile"),
            color: Some(self.default_embed_color),
            thumbnail: target_avatar.map(|url| EmbedThumbnail { url }),
            fields: vec![
                EmbedField {
                    name: "Interactions".to_string(),
                    value: format!(
                        "Given: **{}** • Received: **{}**",
                        summary.total_given, summary.total_received
                    ),
                    inline: true,
                },
                EmbedField {
                    name: "Favorite Reaction".to_string(),
                    value: fav_text,
                    inline: true,
                },
                EmbedField {
                    name: "Top Partner".to_string(),
                    value: top_partner_text,
                    inline: true,
                },
                EmbedField {
                    name: "Marriage".to_string(),
                    value: marriage_text,
                    inline: false,
                },
                EmbedField {
                    name: "Family".to_string(),
                    value: family_text,
                    inline: false,
                },
                EmbedField {
                    name: "Game Stats".to_string(),
                    value: format!(
                        "**{total_wins}W / {total_losses}L / {total_draws}D** • Roulette Points: **{roulette_points}**"
                    ),
                    inline: false,
                },
                EmbedField {
                    name: "Badges".to_string(),
                    value: badges_text,
                    inline: false,
                },
            ],
            ..Default::default()
        };

        respond_embed(client.as_ref(), &interaction, embed, 0).await;
    }

    async fn handle_vibe(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let Some(data) = interaction.application_command_data() else {
            return;
        };
        let (invoker_id, invoker_name, invoker_avatar) = helpers::invoker_info(&interaction);
        let target_id = data.get_user_id("user").unwrap_or(&invoker_id);
        if target_id.is_empty() {
            reply_ephemeral(client.as_ref(), &interaction, "Could not identify user.").await;
            return;
        }
        let target_name = target_display_name(data, target_id, &invoker_id, &invoker_name);
        let target_avatar = target_avatar_url(data, target_id, &invoker_id, &invoker_avatar);
        let date_utc = Utc::now().format("%Y-%m-%d").to_string();
        let vibe = compute_daily_vibe(target_id, &date_utc);

        let embed = Embed {
            title: format!("{target_name}'s Daily Vibe — {}", vibe.mood_title),
            description: format!("{} **{}%**\n\n{}", vibe.bar, vibe.score, vibe.reading),
            color: Some(vibe.color_hex),
            thumbnail: target_avatar.map(|url| EmbedThumbnail { url }),
            fields: vec![
                EmbedField {
                    name: "Aura Color".to_string(),
                    value: format!("{} (`#{:06X}`)", vibe.color_name, vibe.color_hex),
                    inline: true,
                },
                EmbedField {
                    name: "Date (UTC)".to_string(),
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

fn format_family_line(label: &str, entries: &[(String, i64)], max_len: usize) -> String {
    let prefix = format!("{label} ({}): ", entries.len());
    let mut out = prefix.clone();
    for (idx, (id, _)) in entries.iter().enumerate() {
        let sep = if idx == 0 { "" } else { ", " };
        let mention = format!("<@{id}>");
        let remaining = entries.len() - idx;
        let suffix_after_this = if remaining > 1 {
            format!(" ...and {} more", remaining - 1)
        } else {
            String::new()
        };
        if out.len() + sep.len() + mention.len() + suffix_after_this.len() > max_len {
            let overflow = if idx == 0 {
                format!("...and {remaining} more")
            } else {
                format!(" ...and {remaining} more")
            };
            out.push_str(&overflow);
            break;
        }
        out.push_str(sep);
        out.push_str(&mention);
    }
    out
}

fn format_family(family: &FamilyInfo) -> String {
    if family.parents.is_empty() && family.children.is_empty() {
        return "No family members yet".to_string();
    }
    let both = !family.parents.is_empty() && !family.children.is_empty();
    let per_line_max = if both { 500 } else { 1000 };
    let mut lines = Vec::new();
    if !family.parents.is_empty() {
        lines.push(format_family_line("Parents", &family.parents, per_line_max));
    }
    if !family.children.is_empty() {
        lines.push(format_family_line(
            "Children",
            &family.children,
            per_line_max,
        ));
    }
    lines.join("\n")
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

fn disabled_proposal_buttons(proposal_id: i64) -> Vec<ActionRow> {
    vec![ActionRow {
        components: vec![
            Component::Button {
                custom_id: format!("{MARRY_UI_PREFIX}acc:{proposal_id}"),
                label: "Accept".to_string(),
                style: ButtonStyle::Success,
                disabled: true,
                url: None,
            },
            Component::Button {
                custom_id: format!("{MARRY_UI_PREFIX}dec:{proposal_id}"),
                label: "Decline".to_string(),
                style: ButtonStyle::Danger,
                disabled: true,
                url: None,
            },
        ],
    }]
}

fn disabled_divorce_buttons(owner_id: &str) -> Vec<ActionRow> {
    vec![ActionRow {
        components: vec![
            Component::Button {
                custom_id: format!("{MARRY_UI_PREFIX}div_yes:{owner_id}"),
                label: "Confirm Divorce".to_string(),
                style: ButtonStyle::Danger,
                disabled: true,
                url: None,
            },
            Component::Button {
                custom_id: format!("{MARRY_UI_PREFIX}div_no:{owner_id}"),
                label: "Cancel Divorce".to_string(),
                style: ButtonStyle::Secondary,
                disabled: true,
                url: None,
            },
        ],
    }]
}

fn friendly_marriage_error(msg: &str) -> String {
    if msg.contains("proposer is already married") {
        "You are already married!".to_string()
    } else if msg.contains("target is already married") {
        "That user is already married!".to_string()
    } else if msg.contains("only the target may accept") {
        "Only the person who was proposed to can accept this proposal.".to_string()
    } else if msg.contains("only the proposer or target may decline") {
        "Only the proposer or target can decline this proposal.".to_string()
    } else if msg.contains("proposal is already") {
        "This proposal has already been answered.".to_string()
    } else if msg.contains("proposal not found") {
        "That marriage proposal could not be found.".to_string()
    } else {
        "Could not complete that marriage action right now.".to_string()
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
