pub mod error;
pub mod graph;
pub mod matrix;
pub mod number;
pub mod parser;

use std::sync::Arc;

use tracing::error;

use crate::bot::client::DiscordClient;
use crate::bot::embed::{apply_guild_theme, parse_hex_color, sanitize_embed_bounds};
use crate::bot::router::Router;
use crate::bot::types::{
    CommandChoice, CommandDef, CommandKind, CommandOptionDef, CommandOptionType,
    CommandOptionValue, Embed, EmbedField, EmbedImage, InstallationContextType, Interaction,
    InteractionContextType, InteractionResponse, InteractionResponseData, InteractionResponseType,
    EPHEMERAL_FLAG,
};
use crate::i18n::{pick, tr_de_loc, Locale};
use crate::store::{GuildRepo, GuildSettings};

pub use error::MathError;
pub use graph::render_function_graph;
pub use matrix::{Matrix, MAX_MATRIX_DIM};
pub use number::{AngleUnit, Number};
pub use parser::{
    evaluate, evaluate_with_steps, evaluate_with_vars, Value, MAX_INPUT_LEN, MAX_RECURSION_DEPTH,
    MAX_STATEMENTS, MAX_STEPS, MAX_TOKENS,
};

const COLOR_ERROR: u32 = 0xE74C3C;

pub struct MathService {
    guilds: Arc<GuildRepo>,
    default_embed_color: u32,
}

impl MathService {
    pub fn new(guilds: Arc<GuildRepo>, default_embed_color: u32) -> Self {
        Self {
            guilds,
            default_embed_color,
        }
    }

    async fn load_guild_settings_best_effort(&self, guild_id: &str) -> GuildSettings {
        if guild_id.is_empty() {
            return GuildSettings::default();
        }
        self.guilds
            .get(guild_id)
            .await
            .unwrap_or_else(|_| GuildSettings {
                guild_id: guild_id.to_string(),
                ..Default::default()
            })
    }

    pub async fn handle_calculate(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let locale = Locale::from_interaction(&interaction);
        let Some(cmd) = interaction.application_command_data() else {
            return;
        };

        let (is_learn, expression, angle, ephemeral, graph) = match cmd.options.first() {
            Some(opt) => match &opt.value {
                CommandOptionValue::SubCommand(sub_opts) => {
                    let expr = find_str_opt(sub_opts, "expression").unwrap_or("").trim();
                    let ang = match find_str_opt(sub_opts, "angle") {
                        Some("deg") => AngleUnit::Deg,
                        _ => AngleUnit::Rad,
                    };
                    let eph = find_bool_opt(sub_opts, "ephemeral").unwrap_or(false);
                    let gr = find_bool_opt(sub_opts, "graph").unwrap_or(false);
                    (opt.name == "learn", expr, ang, eph, gr)
                }
                _ => {
                    let expr = cmd.get_string("expression").unwrap_or("").trim();
                    let ang = match cmd.get_string("angle") {
                        Some("deg") => AngleUnit::Deg,
                        _ => AngleUnit::Rad,
                    };
                    let eph = cmd.get_bool("ephemeral").unwrap_or(false);
                    let gr = cmd.get_bool("graph").unwrap_or(false);
                    (false, expr, ang, eph, gr)
                }
            },
            None => (false, "", AngleUnit::Rad, false, false),
        };

        if expression.is_empty() {
            let err = MathError::SyntaxError(
                pick(locale, "empty expression", "boş ifade", "leerer Ausdruck").to_string(),
            );
            self.send_error(client.as_ref(), &interaction, locale, &err)
                .await;
            return;
        }

        let theme = self
            .load_guild_settings_best_effort(&interaction.guild_id)
            .await;

        let flags = if ephemeral { EPHEMERAL_FLAG } else { 0 };

        if graph {
            let accent = parse_hex_color(&theme.embed_color, self.default_embed_color)
                .unwrap_or(self.default_embed_color);
            let png = match render_function_graph(expression, angle, accent) {
                Ok(bytes) => bytes,
                Err(err) => {
                    self.send_error(client.as_ref(), &interaction, locale, &err)
                        .await;
                    return;
                }
            };

            let mut embed = Embed {
                image: Some(EmbedImage {
                    url: "attachment://graph.png".to_string(),
                }),
                ..Default::default()
            };
            apply_guild_theme(
                &mut embed,
                &theme.embed_color,
                &theme.embed_footer,
                self.default_embed_color,
            );
            sanitize_embed_bounds(&mut embed);

            let resp = InteractionResponse {
                kind: InteractionResponseType::ChannelMessageWithSource,
                data: Some(InteractionResponseData {
                    embeds: vec![embed],
                    files: vec![("graph.png".to_string(), png)],
                    flags,
                    ..Default::default()
                }),
            };
            if let Err(err) = client.interaction_respond(&interaction, resp).await {
                error!(error = %err, "failed to send math graph response");
            }
            return;
        }

        let (value, steps) = if is_learn {
            match evaluate_with_steps(expression, angle) {
                Ok((v, s)) => (v, Some(s)),
                Err(err) => {
                    self.send_error(client.as_ref(), &interaction, locale, &err)
                        .await;
                    return;
                }
            }
        } else {
            match evaluate(expression, angle) {
                Ok(v) => (v, None),
                Err(err) => {
                    self.send_error(client.as_ref(), &interaction, locale, &err)
                        .await;
                    return;
                }
            }
        };

        let expr_display = format_inline_code(expression);
        let result_display = match value {
            Value::Scalar(n) => format_inline_code(&n.format_human()),
            Value::Matrix(m) => m.format_code_block(),
        };

        let mut fields = vec![EmbedField {
            name: pick(locale, "Expression", "İfade", "Ausdruck").to_string(),
            value: expr_display,
            inline: false,
        }];
        if let Some(step_list) = steps {
            fields.push(EmbedField {
                name: pick(locale, "Steps", "Adımlar", "Schritte").to_string(),
                value: format_steps(&step_list, locale),
                inline: false,
            });
        }
        fields.push(EmbedField {
            name: pick(locale, "Result", "Sonuç", "Ergebnis").to_string(),
            value: result_display,
            inline: false,
        });

        let title = if is_learn {
            pick(
                locale,
                "Calculator — Step by Step",
                "Hesap Makinesi — Adım Adım",
                "Taschenrechner — Schritt für Schritt",
            )
        } else {
            pick(locale, "Calculator", "Hesap Makinesi", "Taschenrechner")
        };

        let mut embed = Embed {
            title: title.to_string(),
            fields,
            ..Default::default()
        };

        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);

        let resp = InteractionResponse {
            kind: InteractionResponseType::ChannelMessageWithSource,
            data: Some(InteractionResponseData {
                embeds: vec![embed],
                flags,
                ..Default::default()
            }),
        };
        if let Err(err) = client.interaction_respond(&interaction, resp).await {
            error!(error = %err, "failed to send math calculation response");
        }
    }

    async fn send_error(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        locale: Locale,
        math_err: &MathError,
    ) {
        let mut embed = Embed {
            title: pick(locale, "Math Error", "Matematik Hatası", "Mathematikfehler").to_string(),
            description: math_err.localized(locale),
            color: Some(COLOR_ERROR),
            ..Default::default()
        };
        sanitize_embed_bounds(&mut embed);

        let resp = InteractionResponse {
            kind: InteractionResponseType::ChannelMessageWithSource,
            data: Some(InteractionResponseData {
                embeds: vec![embed],
                flags: EPHEMERAL_FLAG,
                ..Default::default()
            }),
        };
        if let Err(err) = client.interaction_respond(interaction, resp).await {
            error!(error = %err, "failed to send math error response");
        }
    }
}

fn format_inline_code(text: &str) -> String {
    if text.contains('`') {
        format!("```\n{text}\n```")
    } else {
        format!("`{text}`")
    }
}

fn find_str_opt<'a>(opts: &'a [crate::bot::types::CommandOption], name: &str) -> Option<&'a str> {
    opts.iter()
        .find(|o| o.name == name)
        .and_then(|o| match &o.value {
            CommandOptionValue::String(s) => Some(s.as_str()),
            _ => None,
        })
}

fn find_bool_opt(opts: &[crate::bot::types::CommandOption], name: &str) -> Option<bool> {
    opts.iter()
        .find(|o| o.name == name)
        .and_then(|o| match o.value {
            CommandOptionValue::Boolean(b) => Some(b),
            _ => None,
        })
}

fn format_steps(steps: &[String], locale: Locale) -> String {
    if steps.is_empty() {
        return pick(
            locale,
            "No intermediate steps — value evaluated directly.",
            "Ara adım yok — değer doğrudan hesaplandı.",
            "Keine Zwischenschritte — Wert direkt ausgewertet.",
        )
        .to_string();
    }
    const MAX_FIELD_LEN: usize = 1024;
    let mut out = String::new();
    for (idx, step) in steps.iter().enumerate() {
        let line = format!("{}. `{step}`", idx + 1);
        let sep_len = usize::from(!out.is_empty());
        if out.chars().count() + sep_len + line.chars().count() > MAX_FIELD_LEN.saturating_sub(4) {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str("...");
            break;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&line);
    }
    out
}

fn shared_calc_options() -> Vec<CommandOptionDef> {
    vec![
        CommandOptionDef {
            kind: CommandOptionType::String,
            name: "expression".to_string(),
            description: "The math expression to evaluate (e.g. 2+2, x=5; sin(x), [[1,2],[3,4]])."
                .to_string(),
            description_localizations: tr_de_loc(
                "Hesaplanacak matematiksel ifade (örn. 2+2, x=5; sin(x), [[1,2],[3,4]]).",
                "Der zu berechnende Ausdruck (z. B. 2+2, x=5; sin(x), [[1,2],[3,4]]).",
            ),
            required: true,
            ..Default::default()
        },
        CommandOptionDef {
            kind: CommandOptionType::String,
            name: "angle".to_string(),
            description: "Angle unit for trigonometric functions (default: rad).".to_string(),
            description_localizations: tr_de_loc(
                "Trigonometrik fonksiyonlar için açı birimi (varsayılan: rad).",
                "Winkeleinheit für trigonometrische Funktionen (Standard: rad).",
            ),
            required: false,
            choices: vec![
                CommandChoice {
                    name: "Radians (rad)".to_string(),
                    value: "rad".to_string(),
                    name_localizations: tr_de_loc("Radyan (rad)", "Bogenmaß (rad)"),
                },
                CommandChoice {
                    name: "Degrees (deg)".to_string(),
                    value: "deg".to_string(),
                    name_localizations: tr_de_loc("Derece (deg)", "Grad (deg)"),
                },
            ],
            ..Default::default()
        },
        CommandOptionDef {
            kind: CommandOptionType::Boolean,
            name: "ephemeral".to_string(),
            description: "Show the result only to you (default: false).".to_string(),
            description_localizations: tr_de_loc(
                "Sonucu yalnızca sana göster (varsayılan: false).",
                "Ergebnis nur dir anzeigen (Standard: false).",
            ),
            required: false,
            ..Default::default()
        },
        CommandOptionDef {
            kind: CommandOptionType::Boolean,
            name: "graph".to_string(),
            description: "Render the function as a graph image only (default: false).".to_string(),
            description_localizations: tr_de_loc(
                "Fonksiyonu yalnızca grafik görseli olarak çiz (varsayılan: false).",
                "Zeichne die Funktion nur als Diagramm (Standard: false).",
            ),
            required: false,
            ..Default::default()
        },
    ]
}

fn build_command_def(name: &str) -> CommandDef {
    CommandDef {
        name: name.to_string(),
        description: "Evaluate a math expression, function, variable, or matrix.".to_string(),
        description_localizations: tr_de_loc(
            "Matematiksel bir ifadeyi, fonksiyonu, değişkeni veya matrisi hesapla.",
            "Berechne einen mathematischen Ausdruck, eine Funktion, Variable oder Matrix.",
        ),
        kind: CommandKind::ChatInput,
        dm_permission: Some(true),
        contexts: Some(vec![
            InteractionContextType::Guild,
            InteractionContextType::BotDm,
            InteractionContextType::PrivateChannel,
        ]),
        integration_types: Some(vec![
            InstallationContextType::Guild,
            InstallationContextType::User,
        ]),
        options: vec![
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "solve".to_string(),
                description: "Calculate the final result directly.".to_string(),
                description_localizations: tr_de_loc(
                    "Nihai sonucu doğrudan hesapla.",
                    "Berechne das Endergebnis direkt.",
                ),
                options: shared_calc_options(),
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "learn".to_string(),
                description: "Show step-by-step how the expression is evaluated.".to_string(),
                description_localizations: tr_de_loc(
                    "İfadenin nasıl hesaplandığını adım adım göster.",
                    "Zeige Schritt für Schritt, wie der Ausdruck berechnet wird.",
                ),
                options: shared_calc_options(),
                ..Default::default()
            },
        ],
        ..Default::default()
    }
}

pub fn register(
    router: &Router,
    guilds: Arc<GuildRepo>,
    default_embed_color: u32,
) -> Arc<MathService> {
    let svc = Arc::new(MathService::new(guilds, default_embed_color));
    for name in ["math", "calc"] {
        let handler_svc = svc.clone();
        router.register_command(build_command_def(name), 0, move |client, interaction| {
            let s = handler_svc.clone();
            Box::pin(async move { s.handle_calculate(client, interaction).await })
        });
    }
    svc
}
