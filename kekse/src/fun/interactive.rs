use std::sync::Arc;

use tracing::{error, warn};

use crate::bot::client::DiscordClient;
use crate::bot::router::{reply_ephemeral, Router};
use crate::bot::types::{
    ActionRow, ApplicationCommandData, ButtonStyle, CommandDef, CommandKind, CommandOption,
    CommandOptionDef, CommandOptionType, Component, Embed, EmbedAuthor, EmbedImage, Interaction,
    InteractionResponse, InteractionResponseData, InteractionResponseType,
};
use crate::i18n::tr_de_loc;
use crate::store::{FunRepo, StoreError};

use super::gif::GifProvider;
use super::helpers;
use super::image_engine;
use super::media::ImageFetcher;

pub const REACT_UI_PREFIX: &str = "fun_react:";
pub const ADOPT_UI_PREFIX: &str = "fun_adopt:";
pub const SHIP_UI_PREFIX: &str = "fun_ship:";

const COLOR_AFFECTION: u32 = 0xFF6B9D;
const COLOR_COMBAT: u32 = 0xFF7A45;
const COLOR_SOCIAL: u32 = 0x5B8DEF;
const COLOR_ADOPT: u32 = 0xF5B731;
const COLOR_SHIP: u32 = 0xFF5C8A;

const MAX_CUSTOM_ID_LEN: usize = 100;

struct ReactionSpec {
    cmd: &'static str,
    title: &'static str,
    description: &'static str,
    color: u32,
    user_required: bool,
    past_verb: &'static str,
    solo_text: &'static str,
    buttons: &'static [ReactionButtonSpec],
}

struct ReactionButtonSpec {
    action_key: &'static str,
    label: &'static str,
    style: ButtonStyle,
}

const REACTIONS: &[ReactionSpec] = &[
    ReactionSpec {
        cmd: "hug",
        title: "Hug",
        description: "Give someone a warm hug.",
        color: COLOR_AFFECTION,
        user_required: true,
        past_verb: "hugged",
        solo_text: "",
        buttons: &[ReactionButtonSpec {
            action_key: "hug",
            label: "ImHug",
            style: ButtonStyle::Primary,
        }],
    },
    ReactionSpec {
        cmd: "kiss",
        title: "Kiss",
        description: "Send someone a kiss.",
        color: COLOR_AFFECTION,
        user_required: true,
        past_verb: "kissed",
        solo_text: "",
        buttons: &[
            ReactionButtonSpec {
                action_key: "kiss",
                label: "ImKiss",
                style: ButtonStyle::Primary,
            },
            ReactionButtonSpec {
                action_key: "blush",
                label: "Blush",
                style: ButtonStyle::Secondary,
            },
        ],
    },
    ReactionSpec {
        cmd: "slap",
        title: "Slap",
        description: "Give someone a playful slap.",
        color: COLOR_COMBAT,
        user_required: true,
        past_verb: "slapped",
        solo_text: "",
        buttons: &[
            ReactionButtonSpec {
                action_key: "slap",
                label: "ImSlap",
                style: ButtonStyle::Primary,
            },
            ReactionButtonSpec {
                action_key: "revenge",
                label: "Revenge",
                style: ButtonStyle::Danger,
            },
        ],
    },
    ReactionSpec {
        cmd: "bonk",
        title: "Bonk",
        description: "Bonk someone gently on the head.",
        color: COLOR_COMBAT,
        user_required: true,
        past_verb: "bonked",
        solo_text: "",
        buttons: &[ReactionButtonSpec {
            action_key: "bonk",
            label: "ImBonk",
            style: ButtonStyle::Primary,
        }],
    },
    ReactionSpec {
        cmd: "pat",
        title: "Headpat",
        description: "Pat someone on the head.",
        color: COLOR_AFFECTION,
        user_required: true,
        past_verb: "patted",
        solo_text: "",
        buttons: &[ReactionButtonSpec {
            action_key: "pat",
            label: "ImPat",
            style: ButtonStyle::Primary,
        }],
    },
    ReactionSpec {
        cmd: "cuddle",
        title: "Cuddle",
        description: "Cuddle up with someone.",
        color: COLOR_AFFECTION,
        user_required: true,
        past_verb: "cuddled",
        solo_text: "",
        buttons: &[ReactionButtonSpec {
            action_key: "cuddle",
            label: "ImCuddle",
            style: ButtonStyle::Primary,
        }],
    },
    ReactionSpec {
        cmd: "poke",
        title: "Poke",
        description: "Poke someone to get their attention.",
        color: COLOR_SOCIAL,
        user_required: true,
        past_verb: "poked",
        solo_text: "",
        buttons: &[ReactionButtonSpec {
            action_key: "poke",
            label: "ImPoke",
            style: ButtonStyle::Primary,
        }],
    },
    ReactionSpec {
        cmd: "bite",
        title: "Bite",
        description: "Give someone a playful bite.",
        color: COLOR_COMBAT,
        user_required: true,
        past_verb: "bit",
        solo_text: "",
        buttons: &[
            ReactionButtonSpec {
                action_key: "bite",
                label: "ImBite",
                style: ButtonStyle::Primary,
            },
            ReactionButtonSpec {
                action_key: "hurt",
                label: "Ouch!",
                style: ButtonStyle::Secondary,
            },
        ],
    },
    ReactionSpec {
        cmd: "highfive",
        title: "Highfive",
        description: "Give someone a highfive.",
        color: COLOR_SOCIAL,
        user_required: true,
        past_verb: "highfived",
        solo_text: "",
        buttons: &[ReactionButtonSpec {
            action_key: "highfive",
            label: "ImHighfive",
            style: ButtonStyle::Primary,
        }],
    },
    ReactionSpec {
        cmd: "punch",
        title: "Punch",
        description: "Throw a playful punch.",
        color: COLOR_COMBAT,
        user_required: true,
        past_verb: "punched",
        solo_text: "",
        buttons: &[
            ReactionButtonSpec {
                action_key: "punch",
                label: "ImPunch",
                style: ButtonStyle::Primary,
            },
            ReactionButtonSpec {
                action_key: "dodge",
                label: "Dodge",
                style: ButtonStyle::Secondary,
            },
        ],
    },
    ReactionSpec {
        cmd: "kick",
        title: "Kick",
        description: "Give someone a playful kick.",
        color: COLOR_COMBAT,
        user_required: true,
        past_verb: "kicked",
        solo_text: "",
        buttons: &[ReactionButtonSpec {
            action_key: "kick",
            label: "ImKick",
            style: ButtonStyle::Primary,
        }],
    },
    ReactionSpec {
        cmd: "wave",
        title: "Wave",
        description: "Wave at someone or everyone.",
        color: COLOR_SOCIAL,
        user_required: false,
        past_verb: "waved at",
        solo_text: "waves at everyone!",
        buttons: &[ReactionButtonSpec {
            action_key: "wave",
            label: "ImWave",
            style: ButtonStyle::Primary,
        }],
    },
    ReactionSpec {
        cmd: "stare",
        title: "Stare",
        description: "Stare intensely at someone.",
        color: COLOR_SOCIAL,
        user_required: true,
        past_verb: "stared at",
        solo_text: "",
        buttons: &[
            ReactionButtonSpec {
                action_key: "stare",
                label: "ImStare",
                style: ButtonStyle::Primary,
            },
            ReactionButtonSpec {
                action_key: "stare_back",
                label: "What?!",
                style: ButtonStyle::Secondary,
            },
        ],
    },
    ReactionSpec {
        cmd: "yeet",
        title: "Yeet",
        description: "Yeet someone across the room.",
        color: COLOR_COMBAT,
        user_required: true,
        past_verb: "yeeted",
        solo_text: "",
        buttons: &[ReactionButtonSpec {
            action_key: "yeet",
            label: "ImYeet",
            style: ButtonStyle::Primary,
        }],
    },
    ReactionSpec {
        cmd: "cry",
        title: "Cry",
        description: "Let the tears flow.",
        color: COLOR_SOCIAL,
        user_required: false,
        past_verb: "cried at",
        solo_text: "is crying... someone comfort them!",
        buttons: &[ReactionButtonSpec {
            action_key: "comfort",
            label: "Comfort (Hug)",
            style: ButtonStyle::Success,
        }],
    },
    ReactionSpec {
        cmd: "dance",
        title: "Dance",
        description: "Show off some dance moves.",
        color: COLOR_SOCIAL,
        user_required: false,
        past_verb: "danced with",
        solo_text: "started dancing!",
        buttons: &[ReactionButtonSpec {
            action_key: "join_dance",
            label: "Join",
            style: ButtonStyle::Success,
        }],
    },
    ReactionSpec {
        cmd: "bully",
        title: "Bully",
        description: "Playfully tease someone.",
        color: COLOR_COMBAT,
        user_required: true,
        past_verb: "bullied",
        solo_text: "",
        buttons: &[ReactionButtonSpec {
            action_key: "counter_bully",
            label: "Fight Back",
            style: ButtonStyle::Danger,
        }],
    },
];

fn find_reaction(cmd: &str) -> Option<&'static ReactionSpec> {
    REACTIONS.iter().find(|r| r.cmd == cmd)
}

pub struct InteractiveService {
    fun_repo: Arc<FunRepo>,
    gif_provider: Arc<dyn GifProvider>,
    image_fetcher: Option<Arc<dyn ImageFetcher>>,
    default_embed_color: u32,
}

impl InteractiveService {
    pub fn new(
        fun_repo: Arc<FunRepo>,
        gif_provider: Arc<dyn GifProvider>,
        default_embed_color: u32,
    ) -> Self {
        Self {
            fun_repo,
            gif_provider,
            image_fetcher: None,
            default_embed_color,
        }
    }

    pub fn with_image_fetcher(mut self, fetcher: Arc<dyn ImageFetcher>) -> Self {
        self.image_fetcher = Some(fetcher);
        self
    }

    pub fn fun_repo(&self) -> &Arc<FunRepo> {
        &self.fun_repo
    }

    pub fn gif_provider(&self) -> &Arc<dyn GifProvider> {
        &self.gif_provider
    }

    pub fn image_fetcher(&self) -> Option<&Arc<dyn ImageFetcher>> {
        self.image_fetcher.as_ref()
    }

    pub fn default_embed_color(&self) -> u32 {
        self.default_embed_color
    }
}

/// Deterministic, order-independent ship compatibility percentage (`0..=100`).
pub fn ship_percent(u1: &str, u2: &str, salt: u64) -> u8 {
    let (a, b) = if u1 <= u2 { (u1, u2) } else { (u2, u1) };
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in a.as_bytes() {
        h ^= u64::from(*byte);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h ^= 0xff;
    h = h.wrapping_mul(0x0100_0000_01b3);
    for byte in b.as_bytes() {
        h ^= u64::from(*byte);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h ^= salt;
    h = h.wrapping_mul(0x0100_0000_01b3);
    ((h ^ (h >> 32)) % 101) as u8
}

fn interactive_command_def() -> CommandDef {
    let mut options: Vec<CommandOptionDef> = REACTIONS
        .iter()
        .map(|spec| CommandOptionDef {
            kind: CommandOptionType::SubCommand,
            name: spec.cmd.to_string(),
            description: spec.description.to_string(),
            options: vec![CommandOptionDef {
                kind: CommandOptionType::User,
                name: "user".to_string(),
                description: if spec.user_required {
                    "Who to react to".to_string()
                } else {
                    "Optional target user".to_string()
                },
                required: spec.user_required,
                ..Default::default()
            }],
            ..Default::default()
        })
        .collect();

    options.push(CommandOptionDef {
        kind: CommandOptionType::SubCommand,
        name: "ship".to_string(),
        description: "Check the compatibility score between two users.".to_string(),
        options: vec![
            CommandOptionDef {
                kind: CommandOptionType::User,
                name: "user".to_string(),
                description: "First user".to_string(),
                required: true,
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::User,
                name: "user2".to_string(),
                description: "Second user (defaults to you)".to_string(),
                required: false,
                ..Default::default()
            },
        ],
        ..Default::default()
    });

    options.push(CommandOptionDef {
        kind: CommandOptionType::SubCommand,
        name: "adopt".to_string(),
        description: "Offer to adopt another user into your family.".to_string(),
        options: vec![CommandOptionDef {
            kind: CommandOptionType::User,
            name: "user".to_string(),
            description: "Who to adopt".to_string(),
            required: true,
            ..Default::default()
        }],
        ..Default::default()
    });

    CommandDef {
        name: "interactive".to_string(),
        description: "Interactive anime reactions, ships, and adoptions.".to_string(),
        description_localizations: tr_de_loc(
            "Etkileşimli anime tepkileri, eşleştirmeler ve evlat edinme.",
            "Interaktive Anime-Reaktionen, Ships und Adoptionen.",
        ),
        kind: CommandKind::ChatInput,
        contexts: Some(helpers::all_contexts()),
        integration_types: Some(helpers::all_installations()),
        options,
        ..Default::default()
    }
}

pub fn register_interactive(router: &Router, svc: Arc<InteractiveService>) {
    let cmd_svc = svc.clone();
    router.register_command(interactive_command_def(), 0, move |client, interaction| {
        let svc = cmd_svc.clone();
        Box::pin(async move {
            handle_command(svc, client, interaction).await;
        })
    });

    let react_svc = svc.clone();
    router.register_component_with_perm(REACT_UI_PREFIX, 0, false, move |client, interaction| {
        let svc = react_svc.clone();
        Box::pin(async move {
            handle_react_button(svc, client, interaction).await;
        })
    });

    let adopt_svc = svc.clone();
    router.register_component_with_perm(ADOPT_UI_PREFIX, 0, false, move |client, interaction| {
        let svc = adopt_svc.clone();
        Box::pin(async move {
            handle_adopt_button(svc, client, interaction).await;
        })
    });

    let ship_svc = svc;
    router.register_component_with_perm(SHIP_UI_PREFIX, 0, false, move |client, interaction| {
        let svc = ship_svc.clone();
        Box::pin(async move {
            handle_ship_button(svc, client, interaction).await;
        })
    });
}

async fn handle_command(
    svc: Arc<InteractiveService>,
    client: Arc<dyn DiscordClient>,
    interaction: Interaction,
) {
    let Some(data) = interaction.application_command_data() else {
        reply_ephemeral(client.as_ref(), &interaction, "Invalid command payload.").await;
        return;
    };
    let Some((sub, sub_opts)) = data.subcommand() else {
        reply_ephemeral(client.as_ref(), &interaction, "Please choose a subcommand.").await;
        return;
    };

    match sub {
        "ship" => handle_ship_command(svc, client, &interaction, data, sub_opts).await,
        "adopt" => handle_adopt_command(svc, client, &interaction, data, sub_opts).await,
        other => {
            let Some(spec) = find_reaction(other) else {
                reply_ephemeral(client.as_ref(), &interaction, "Unknown interactive action.").await;
                return;
            };
            handle_reaction_command(svc, client, &interaction, spec, sub_opts).await;
        }
    }
}

async fn handle_reaction_command(
    svc: Arc<InteractiveService>,
    client: Arc<dyn DiscordClient>,
    interaction: &Interaction,
    spec: &'static ReactionSpec,
    sub_opts: &[CommandOption],
) {
    let (actor_id, actor_name, actor_avatar) = helpers::invoker_info(interaction);
    let target_id = ApplicationCommandData::get_sub_user_id(sub_opts, "user")
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if spec.user_required && target_id.is_none() {
        reply_ephemeral(
            client.as_ref(),
            interaction,
            "Please select a user for this reaction.",
        )
        .await;
        return;
    }

    let deferred = client
        .interaction_respond(
            interaction,
            InteractionResponse {
                kind: InteractionResponseType::DeferredChannelMessageWithSource,
                data: None,
            },
        )
        .await
        .map_err(|err| {
            error!(error = %err, action = spec.cmd, "failed to defer reaction command");
        })
        .is_ok();

    let description = if let Some(tid) = target_id {
        match svc
            .fun_repo
            .increment_interaction(&actor_id, tid, spec.cmd)
            .await
        {
            Ok(count) => format!(
                "You {} <@{tid}> for the {} time!",
                spec.past_verb,
                helpers::ordinal(count)
            ),
            Err(err) => {
                error!(error = %err, action = spec.cmd, "failed to increment interaction counter");
                format!("You {} <@{tid}>!", spec.past_verb)
            }
        }
    } else {
        format!("<@{actor_id}> {}", spec.solo_text)
    };

    let image = fetch_embed_image(svc.gif_provider.as_ref(), spec.cmd).await;
    let target_slot = target_id.unwrap_or("0");
    let components = reaction_buttons_row(spec.buttons, &actor_id, target_slot);

    let embed = Embed {
        title: spec.title.to_string(),
        description,
        color: Some(spec.color),
        author: Some(EmbedAuthor {
            name: actor_name,
            icon_url: actor_avatar,
        }),
        image,
        ..Default::default()
    };

    let data = InteractionResponseData {
        embeds: vec![embed],
        components,
        ..Default::default()
    };
    if deferred {
        if let Err(err) = client.interaction_response_edit_complex(interaction, data).await {
            error!(error = %err, action = spec.cmd, "failed to edit deferred reaction response");
        }
    } else {
        let resp = InteractionResponse {
            kind: InteractionResponseType::ChannelMessageWithSource,
            data: Some(data),
        };
        if let Err(err) = client.interaction_respond(interaction, resp).await {
            error!(error = %err, action = spec.cmd, "failed to send reaction response");
        }
    }
}

async fn handle_react_button(
    svc: Arc<InteractiveService>,
    client: Arc<dyn DiscordClient>,
    interaction: Interaction,
) {
    let Some(comp) = interaction.message_component_data() else {
        return;
    };
    let Some((action_key, orig_actor_id, orig_target_id)) =
        parse_three_parts(&comp.custom_id, REACT_UI_PREFIX)
    else {
        reply_ephemeral(client.as_ref(), &interaction, "Invalid reaction button.").await;
        return;
    };

    let (clicker_id, clicker_name, clicker_avatar) = helpers::invoker_info(&interaction);
    if orig_target_id != "0" {
        if clicker_id != orig_target_id {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "Only the target of this reaction can use this button.",
            )
            .await;
            return;
        }
    } else if clicker_id == orig_actor_id {
        reply_ephemeral(
            client.as_ref(),
            &interaction,
            "You can't react to your own action! Wait for someone else to respond.",
        )
        .await;
        return;
    }

    let (db_action, title, verb_phrase, color, chain_spec) = match action_key {
        "blush" => ("blush", "Blush", "blushed at", COLOR_AFFECTION, None),
        "revenge" => ("revenge", "Revenge", "got revenge on", COLOR_COMBAT, None),
        "hurt" => ("hurt", "Ouch!", "cried out in pain at", COLOR_SOCIAL, None),
        "dodge" => ("dodge", "Dodge", "smoothly dodged", COLOR_SOCIAL, None),
        "stare_back" => ("stare_back", "What?!", "glared back at", COLOR_SOCIAL, None),
        "comfort" => ("hug", "Comfort Hug", "comforted", COLOR_AFFECTION, None),
        "join_dance" => (
            "dance",
            "Dance Together",
            "joined dancing with",
            COLOR_SOCIAL,
            None,
        ),
        "counter_bully" => (
            "counter_bully",
            "Fight Back",
            "fought back against",
            COLOR_COMBAT,
            None,
        ),
        other => {
            if let Some(spec) = find_reaction(other) {
                (spec.cmd, spec.title, spec.past_verb, spec.color, Some(spec))
            } else {
                reply_ephemeral(client.as_ref(), &interaction, "Unknown reaction action.").await;
                return;
            }
        }
    };

    let deferred = client
        .interaction_respond(
            &interaction,
            InteractionResponse {
                kind: InteractionResponseType::DeferredChannelMessageWithSource,
                data: None,
            },
        )
        .await
        .map_err(|err| {
            error!(error = %err, action = action_key, "failed to defer reaction button");
        })
        .is_ok();

    let description = match svc
        .fun_repo
        .increment_interaction(&clicker_id, orig_actor_id, db_action)
        .await
    {
        Ok(count) => format!(
            "You {verb_phrase} <@{orig_actor_id}> for the {} time!",
            helpers::ordinal(count)
        ),
        Err(err) => {
            error!(error = %err, action = db_action, "failed to increment counter-reaction");
            format!("You {verb_phrase} <@{orig_actor_id}>!")
        }
    };

    let image = fetch_embed_image(svc.gif_provider.as_ref(), action_key).await;
    let components = chain_spec
        .map(|spec| reaction_buttons_row(spec.buttons, &clicker_id, orig_actor_id))
        .unwrap_or_default();

    let embed = Embed {
        title: title.to_string(),
        description,
        color: Some(if color == 0 {
            svc.default_embed_color
        } else {
            color
        }),
        author: Some(EmbedAuthor {
            name: clicker_name,
            icon_url: clicker_avatar,
        }),
        image,
        ..Default::default()
    };

    let data = InteractionResponseData {
        embeds: vec![embed],
        components,
        ..Default::default()
    };
    if deferred {
        if let Err(err) = client.interaction_response_edit_complex(&interaction, data).await {
            error!(error = %err, action = action_key, "failed to edit deferred reaction button response");
        }
    } else {
        let resp = InteractionResponse {
            kind: InteractionResponseType::ChannelMessageWithSource,
            data: Some(data),
        };
        if let Err(err) = client.interaction_respond(&interaction, resp).await {
            error!(error = %err, action = action_key, "failed to respond to reaction button");
        }
    }
}

async fn handle_adopt_command(
    svc: Arc<InteractiveService>,
    client: Arc<dyn DiscordClient>,
    interaction: &Interaction,
    data: &ApplicationCommandData,
    sub_opts: &[CommandOption],
) {
    let (proposer_id, proposer_name, proposer_avatar) = helpers::invoker_info(interaction);
    let Some(target_id) = ApplicationCommandData::get_sub_user_id(sub_opts, "user") else {
        reply_ephemeral(
            client.as_ref(),
            interaction,
            "Please select a user to adopt.",
        )
        .await;
        return;
    };

    if target_id == proposer_id {
        reply_ephemeral(client.as_ref(), interaction, "You can't adopt yourself!").await;
        return;
    }

    let is_bot = target_id == client.bot_user_id()
        || data.get_resolved_user(target_id).is_some_and(|u| u.bot);
    if is_bot {
        reply_ephemeral(client.as_ref(), interaction, "You can't adopt a bot!").await;
        return;
    }

    match svc.fun_repo.get_family(&proposer_id).await {
        Ok(family) => {
            if family.children.iter().any(|(id, _)| id == target_id) {
                reply_ephemeral(
                    client.as_ref(),
                    interaction,
                    "You have already adopted this user!",
                )
                .await;
                return;
            }
            if family.parents.iter().any(|(id, _)| id == target_id) {
                reply_ephemeral(
                    client.as_ref(),
                    interaction,
                    "You can't adopt your own parent!",
                )
                .await;
                return;
            }
        }
        Err(err) => {
            error!(error = %err, proposer_id = %proposer_id, "failed to load family before adopt");
            reply_ephemeral(
                client.as_ref(),
                interaction,
                "Could not verify family status right now. Please try again.",
            )
            .await;
            return;
        }
    }

    let embed = Embed {
        title: "Adoption Offer".to_string(),
        description: format!("<@{proposer_id}> wants to adopt <@{target_id}>!\nDo you accept?"),
        color: Some(COLOR_ADOPT),
        author: Some(EmbedAuthor {
            name: proposer_name,
            icon_url: proposer_avatar,
        }),
        ..Default::default()
    };

    let components = adopt_buttons_row(&proposer_id, target_id, true, false);
    let resp = InteractionResponse {
        kind: InteractionResponseType::ChannelMessageWithSource,
        data: Some(InteractionResponseData {
            embeds: vec![embed],
            components,
            ..Default::default()
        }),
    };
    if let Err(err) = client.interaction_respond(interaction, resp).await {
        error!(error = %err, "failed to send adoption offer");
    }
}

async fn handle_adopt_button(
    svc: Arc<InteractiveService>,
    client: Arc<dyn DiscordClient>,
    interaction: Interaction,
) {
    let Some(comp) = interaction.message_component_data() else {
        return;
    };
    let Some((op, proposer_id, target_id)) = parse_three_parts(&comp.custom_id, ADOPT_UI_PREFIX)
    else {
        reply_ephemeral(client.as_ref(), &interaction, "Invalid adoption button.").await;
        return;
    };

    let (clicker_id, clicker_name, clicker_avatar) = helpers::invoker_info(&interaction);
    if clicker_id != target_id {
        reply_ephemeral(
            client.as_ref(),
            &interaction,
            "Only the invited user can respond to this adoption offer.",
        )
        .await;
        return;
    }

    match op {
        "accept" => {
            let embed = match svc.fun_repo.adopt(proposer_id, target_id).await {
                Ok(()) => Embed {
                    title: "Adoption Accepted".to_string(),
                    description: format!(
                        "<@{proposer_id}> officially adopted <@{target_id}>! Welcome to the family!"
                    ),
                    color: Some(COLOR_ADOPT),
                    ..Default::default()
                },
                Err(StoreError::Validation(msg)) => {
                    let clean = msg
                        .strip_prefix("adopt: ")
                        .unwrap_or(&msg)
                        .trim_end_matches('.');
                    Embed {
                        title: "Adoption Could Not Be Completed".to_string(),
                        description: format!("Could not complete adoption: {clean}."),
                        color: Some(COLOR_COMBAT),
                        ..Default::default()
                    }
                }
                Err(err) => {
                    error!(error = %err, proposer_id, target_id, "failed to persist adoption");
                    Embed {
                        title: "Adoption Could Not Be Completed".to_string(),
                        description: "Could not complete adoption due to an internal error. Please try again later.".to_string(),
                        color: Some(COLOR_COMBAT),
                        ..Default::default()
                    }
                }
            };
            let resp = InteractionResponse {
                kind: InteractionResponseType::UpdateMessage,
                data: Some(InteractionResponseData {
                    embeds: vec![embed],
                    components: adopt_buttons_row(proposer_id, target_id, true, true),
                    ..Default::default()
                }),
            };
            if let Err(err) = client.interaction_respond(&interaction, resp).await {
                error!(error = %err, "failed to update adoption accept message");
            }
        }
        "decline" => {
            let embed = Embed {
                title: "Adoption Declined".to_string(),
                description: format!(
                    "<@{target_id}> politely declined <@{proposer_id}>'s adoption offer."
                ),
                color: Some(COLOR_SOCIAL),
                ..Default::default()
            };
            let resp = InteractionResponse {
                kind: InteractionResponseType::UpdateMessage,
                data: Some(InteractionResponseData {
                    embeds: vec![embed],
                    components: adopt_buttons_row(proposer_id, target_id, true, true),
                    ..Default::default()
                }),
            };
            if let Err(err) = client.interaction_respond(&interaction, resp).await {
                error!(error = %err, "failed to update adoption decline message");
            }
        }
        "counter" => {
            let embed = Embed {
                title: "Adoption Counter-offer".to_string(),
                description: format!(
                    "<@{target_id}> countered! Instead, <@{target_id}> wants to adopt <@{proposer_id}>!\nDo you accept?"
                ),
                color: Some(COLOR_ADOPT),
                author: Some(EmbedAuthor {
                    name: clicker_name,
                    icon_url: clicker_avatar,
                }),
                ..Default::default()
            };
            let resp = InteractionResponse {
                kind: InteractionResponseType::ChannelMessageWithSource,
                data: Some(InteractionResponseData {
                    embeds: vec![embed],
                    components: adopt_buttons_row(target_id, proposer_id, false, false),
                    ..Default::default()
                }),
            };
            if let Err(err) = client.interaction_respond(&interaction, resp).await {
                error!(error = %err, "failed to send adoption counter-offer");
            }
        }
        _ => {
            reply_ephemeral(client.as_ref(), &interaction, "Unknown adoption action.").await;
        }
    }
}

async fn handle_ship_command(
    svc: Arc<InteractiveService>,
    client: Arc<dyn DiscordClient>,
    interaction: &Interaction,
    data: &ApplicationCommandData,
    sub_opts: &[CommandOption],
) {
    let (invoker_id, invoker_name, invoker_avatar) = helpers::invoker_info(interaction);
    let Some(u1) = ApplicationCommandData::get_sub_user_id(sub_opts, "user") else {
        reply_ephemeral(
            client.as_ref(),
            interaction,
            "Please select a user to ship.",
        )
        .await;
        return;
    };
    let u2 = ApplicationCommandData::get_sub_user_id(sub_opts, "user2").unwrap_or(&invoker_id);

    let name1 = ship_user_display_name(data, u1, &invoker_id, &invoker_name);
    let name2 = ship_user_display_name(data, u2, &invoker_id, &invoker_name);

    let Some(fetcher) = svc.image_fetcher.clone() else {
        let (embed, components) = build_ship_payload(u1, u2, 0, invoker_name, invoker_avatar, None);
        let resp = InteractionResponse {
            kind: InteractionResponseType::ChannelMessageWithSource,
            data: Some(InteractionResponseData {
                embeds: vec![embed],
                components,
                ..Default::default()
            }),
        };
        if let Err(err) = client.interaction_respond(interaction, resp).await {
            error!(error = %err, "failed to send ship response");
        }
        return;
    };

    if let Err(err) = client
        .interaction_respond(
            interaction,
            InteractionResponse {
                kind: InteractionResponseType::DeferredChannelMessageWithSource,
                data: None,
            },
        )
        .await
    {
        error!(error = %err, "failed to defer ship response");
        return;
    }

    let av1_url = ship_user_avatar_url(
        client.as_ref(),
        Some(data),
        u1,
        &invoker_id,
        &invoker_avatar,
    )
    .await;
    let av2_url = ship_user_avatar_url(
        client.as_ref(),
        Some(data),
        u2,
        &invoker_id,
        &invoker_avatar,
    )
    .await;
    let card_png = render_ship_card_bytes(
        fetcher.as_ref(),
        av1_url,
        name1,
        av2_url,
        name2,
        ship_percent(u1, u2, 0),
    )
    .await;

    let ship_file = card_png.as_ref().map(|bytes| {
        if image_engine::is_gif_bytes(bytes) {
            "ship.gif"
        } else {
            "ship.png"
        }
    });
    let attachment_url = ship_file.map(|name| format!("attachment://{name}"));
    let (embed, components) = build_ship_payload(
        u1,
        u2,
        0,
        invoker_name,
        invoker_avatar,
        attachment_url.as_deref(),
    );
    let files = match (ship_file, card_png) {
        (Some(name), Some(bytes)) => vec![(name.to_string(), bytes)],
        _ => Vec::new(),
    };
    if let Err(err) = client
        .interaction_response_edit_complex(
            interaction,
            InteractionResponseData {
                embeds: vec![embed],
                components,
                files,
                ..Default::default()
            },
        )
        .await
    {
        error!(error = %err, "failed to edit ship response");
    }
}

async fn handle_ship_button(
    svc: Arc<InteractiveService>,
    client: Arc<dyn DiscordClient>,
    interaction: Interaction,
) {
    let Some(comp) = interaction.message_component_data() else {
        return;
    };
    let Some((action, orig_u1, orig_u2, salt)) = parse_ship_custom_id(&comp.custom_id) else {
        reply_ephemeral(client.as_ref(), &interaction, "Invalid ship button.").await;
        return;
    };

    let (u1, u2, effective_salt) = match action {
        ShipAction::ImShip => (orig_u2, orig_u1, 0u64),
        ShipAction::Retry => (orig_u1, orig_u2, salt),
    };

    let (invoker_id, invoker_name, invoker_avatar) = helpers::invoker_info(&interaction);
    let Some(fetcher) = svc.image_fetcher.clone() else {
        let (embed, components) =
            build_ship_payload(u1, u2, effective_salt, invoker_name, invoker_avatar, None);
        let resp = InteractionResponse {
            kind: InteractionResponseType::ChannelMessageWithSource,
            data: Some(InteractionResponseData {
                embeds: vec![embed],
                components,
                ..Default::default()
            }),
        };
        if let Err(err) = client.interaction_respond(&interaction, resp).await {
            error!(error = %err, "failed to respond to ship button");
        }
        return;
    };

    if let Err(err) = client
        .interaction_respond(
            &interaction,
            InteractionResponse {
                kind: InteractionResponseType::DeferredChannelMessageWithSource,
                data: None,
            },
        )
        .await
    {
        error!(error = %err, "failed to defer ship button response");
        return;
    }

    let name1 = ship_member_name(
        client.as_ref(),
        &interaction,
        u1,
        &invoker_id,
        &invoker_name,
    )
    .await;
    let name2 = ship_member_name(
        client.as_ref(),
        &interaction,
        u2,
        &invoker_id,
        &invoker_name,
    )
    .await;
    let av1_url =
        ship_user_avatar_url(client.as_ref(), None, u1, &invoker_id, &invoker_avatar).await;
    let av2_url =
        ship_user_avatar_url(client.as_ref(), None, u2, &invoker_id, &invoker_avatar).await;
    let card_png = render_ship_card_bytes(
        fetcher.as_ref(),
        av1_url,
        name1,
        av2_url,
        name2,
        ship_percent(u1, u2, effective_salt),
    )
    .await;

    let ship_file = card_png.as_ref().map(|bytes| {
        if image_engine::is_gif_bytes(bytes) {
            "ship.gif"
        } else {
            "ship.png"
        }
    });
    let attachment_url = ship_file.map(|name| format!("attachment://{name}"));
    let (embed, components) = build_ship_payload(
        u1,
        u2,
        effective_salt,
        invoker_name,
        invoker_avatar,
        attachment_url.as_deref(),
    );
    let files = match (ship_file, card_png) {
        (Some(name), Some(bytes)) => vec![(name.to_string(), bytes)],
        _ => Vec::new(),
    };
    if let Err(err) = client
        .interaction_response_edit_complex(
            &interaction,
            InteractionResponseData {
                embeds: vec![embed],
                components,
                files,
                ..Default::default()
            },
        )
        .await
    {
        error!(error = %err, "failed to edit ship button response");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShipAction {
    ImShip,
    Retry,
}

fn parse_ship_custom_id(custom_id: &str) -> Option<(ShipAction, &str, &str, u64)> {
    let rest = custom_id.strip_prefix(SHIP_UI_PREFIX)?;
    let parts: Vec<&str> = rest.split(':').collect();
    match parts.as_slice() {
        [action, u1, u2, salt_str] if !u1.is_empty() && !u2.is_empty() => {
            let salt = salt_str.parse::<u64>().ok()?;
            let act = match *action {
                "im" => ShipAction::ImShip,
                "retry" => ShipAction::Retry,
                _ => return None,
            };
            Some((act, u1, u2, salt))
        }
        // Backwards compatibility with legacy 3-part format: fun_ship:{u1}:{u2}:{salt}
        [u1, u2, salt_str] if !u1.is_empty() && !u2.is_empty() => {
            let salt = salt_str.parse::<u64>().ok()?;
            let act = if salt == 0 {
                ShipAction::ImShip
            } else {
                ShipAction::Retry
            };
            Some((act, u1, u2, salt))
        }
        _ => None,
    }
}

fn build_ship_payload(
    u1: &str,
    u2: &str,
    salt: u64,
    author_name: String,
    author_avatar: String,
    image_url: Option<&str>,
) -> (Embed, Vec<ActionRow>) {
    let pct = ship_percent(u1, u2, salt);
    let bar = helpers::progress_bar(pct, 12);
    let verdict = ship_verdict(pct);

    let embed = Embed {
        title: "Ship Compatibility".to_string(),
        description: format!("<@{u1}> x <@{u2}>\n\n**{pct}%** `{bar}`\n{verdict}"),
        color: Some(COLOR_SHIP),
        author: Some(EmbedAuthor {
            name: author_name,
            icon_url: author_avatar,
        }),
        image: image_url.map(|u| EmbedImage { url: u.to_string() }),
        ..Default::default()
    };

    let im_id = format!("{SHIP_UI_PREFIX}im:{u1}:{u2}:0");
    let retry_id = format!("{SHIP_UI_PREFIX}retry:{u1}:{u2}:{}", salt.saturating_add(1));
    let components = vec![ActionRow {
        components: vec![
            Component::Button {
                custom_id: truncate_custom_id(&im_id),
                label: "ImShip".to_string(),
                style: ButtonStyle::Primary,
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: truncate_custom_id(&retry_id),
                label: "Retry".to_string(),
                style: ButtonStyle::Secondary,
                disabled: false,
                url: None,
            },
        ],
    }];
    (embed, components)
}

fn ship_user_display_name(
    data: &ApplicationCommandData,
    user_id: &str,
    invoker_id: &str,
    invoker_name: &str,
) -> String {
    if let Some(u) = data.get_resolved_user(user_id) {
        if !u.global_name.trim().is_empty() {
            return u.global_name.trim().to_string();
        }
        if !u.username.trim().is_empty() {
            return u.username.trim().to_string();
        }
    }
    if user_id == invoker_id {
        return invoker_name.to_string();
    }
    "User".to_string()
}

async fn ship_member_name(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    user_id: &str,
    invoker_id: &str,
    invoker_name: &str,
) -> String {
    if user_id == invoker_id {
        return invoker_name.to_string();
    }
    if !interaction.guild_id.is_empty() {
        if let Ok(p) = client
            .guild_member_profile(&interaction.guild_id, user_id)
            .await
        {
            if !p.nickname.trim().is_empty() {
                return p.nickname;
            }
            if !p.global_name.trim().is_empty() {
                return p.global_name;
            }
            if !p.username.trim().is_empty() {
                return p.username;
            }
        }
    }
    "User".to_string()
}

async fn ship_user_avatar_url(
    client: &dyn DiscordClient,
    data: Option<&ApplicationCommandData>,
    user_id: &str,
    invoker_id: &str,
    invoker_avatar: &str,
) -> Option<String> {
    if let Some(u) = data.and_then(|d| d.get_resolved_user(user_id)) {
        if !u.avatar_url.trim().is_empty() {
            return Some(u.avatar_url.clone());
        }
    }
    if user_id == invoker_id && !invoker_avatar.trim().is_empty() {
        return Some(invoker_avatar.to_string());
    }
    client
        .user_avatar_url(user_id)
        .await
        .ok()
        .filter(|u| !u.trim().is_empty())
}

async fn render_ship_card_bytes(
    fetcher: &dyn ImageFetcher,
    av1_url: Option<String>,
    name1: String,
    av2_url: Option<String>,
    name2: String,
    pct: u8,
) -> Option<Vec<u8>> {
    let (u1, u2) = match (av1_url, av2_url) {
        (Some(a), Some(b)) => (a, b),
        _ => {
            warn!("missing avatar URL for ship card; falling back to text embed");
            return None;
        }
    };
    let (av1, av2) = match tokio::try_join!(fetcher.fetch_image(&u1), fetcher.fetch_image(&u2)) {
        Ok(pair) => pair,
        Err(err) => {
            warn!(error = %err, "failed to fetch ship card avatars; falling back to text embed");
            return None;
        }
    };
    match helpers::run_bounded_render(move || {
        image_engine::render_ship_card(&av1, &name1, &av2, &name2, pct)
    })
    .await
    {
        Ok(bytes) => Some(bytes),
        Err(err) => {
            warn!(error = %err, "failed to render ship card; falling back to text embed");
            None
        }
    }
}

fn ship_verdict(pct: u8) -> &'static str {
    match pct {
        0..=20 => "Yikes... maybe stay friends.",
        21..=45 => "Could work with a lot of patience.",
        46..=70 => "Solid chemistry! Give it a shot.",
        71..=90 => "Sparks are flying!",
        _ => "Soulmates confirmed!",
    }
}

async fn fetch_embed_image(provider: &dyn GifProvider, category: &str) -> Option<EmbedImage> {
    match provider.fetch_gif(category).await {
        Ok(url) if !url.is_empty() => Some(EmbedImage { url }),
        Ok(_) => None,
        Err(err) => {
            warn!(category, error = %err, "failed to fetch gif; continuing without image");
            None
        }
    }
}

fn reaction_buttons_row(
    buttons: &[ReactionButtonSpec],
    actor_id: &str,
    target_id: &str,
) -> Vec<ActionRow> {
    if buttons.is_empty() {
        return Vec::new();
    }
    let comps = buttons
        .iter()
        .map(|b| {
            let cid = format!("{REACT_UI_PREFIX}{}:{actor_id}:{target_id}", b.action_key);
            Component::Button {
                custom_id: truncate_custom_id(&cid),
                label: b.label.to_string(),
                style: b.style,
                disabled: false,
                url: None,
            }
        })
        .collect();
    vec![ActionRow { components: comps }]
}

fn adopt_buttons_row(
    proposer_id: &str,
    target_id: &str,
    include_counter: bool,
    disabled: bool,
) -> Vec<ActionRow> {
    let mut comps = vec![
        Component::Button {
            custom_id: truncate_custom_id(&format!(
                "{ADOPT_UI_PREFIX}accept:{proposer_id}:{target_id}"
            )),
            label: "Accept".to_string(),
            style: ButtonStyle::Success,
            disabled,
            url: None,
        },
        Component::Button {
            custom_id: truncate_custom_id(&format!(
                "{ADOPT_UI_PREFIX}decline:{proposer_id}:{target_id}"
            )),
            label: "Decline".to_string(),
            style: ButtonStyle::Danger,
            disabled,
            url: None,
        },
    ];
    if include_counter {
        comps.push(Component::Button {
            custom_id: truncate_custom_id(&format!(
                "{ADOPT_UI_PREFIX}counter:{proposer_id}:{target_id}"
            )),
            label: "Counter-offer".to_string(),
            style: ButtonStyle::Secondary,
            disabled,
            url: None,
        });
    }
    vec![ActionRow { components: comps }]
}

fn parse_three_parts<'a>(custom_id: &'a str, prefix: &str) -> Option<(&'a str, &'a str, &'a str)> {
    let rest = custom_id.strip_prefix(prefix)?;
    let mut iter = rest.split(':');
    let a = iter.next().filter(|s| !s.is_empty())?;
    let b = iter.next().filter(|s| !s.is_empty())?;
    let c = iter.next().filter(|s| !s.is_empty())?;
    if iter.next().is_some() {
        return None;
    }
    Some((a, b, c))
}

fn truncate_custom_id(s: &str) -> String {
    if s.len() <= MAX_CUSTOM_ID_LEN {
        return s.to_string();
    }
    s.chars().take(MAX_CUSTOM_ID_LEN).collect()
}
