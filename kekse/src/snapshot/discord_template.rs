use std::fmt;

use serde::de::{self, Deserializer, Visitor};
use serde::{Deserialize, Serialize};

use crate::bot::{ChannelType, PermissionOverwriteData};
use crate::snapshot::{GuildSnapshotData, SnapshotChannel, SnapshotRole};

/// Parsed metadata and normalized snapshot payload from Discord's template API.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscordTemplateData {
    pub code: String,
    pub name: String,
    pub description: String,
    pub usage_count: u64,
    pub snapshot: GuildSnapshotData,
}

/// Extracts and validates a Discord template code from a URL or bare code string.
///
/// Accepts:
/// - `https://discord.new/<code>` or `http://discord.new/<code>` or `discord.new/<code>`
/// - `https://discord.com/template/<code>` (and `http://` or schemeless)
/// - `https://discordapp.com/template/<code>` (and `http://` or schemeless)
/// - bare `<code>`
pub fn parse_template_code(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Template link or code cannot be empty.".to_string());
    }

    let (without_scheme, had_scheme) = strip_http_scheme(trimmed);

    let code = if let Some(rest) = strip_known_template_prefix(without_scheme) {
        let path = rest.split(['?', '#']).next().unwrap_or("");
        let stripped = path.strip_suffix('/').unwrap_or(path);
        if stripped.is_empty() {
            return Err("Template link is missing the template code.".to_string());
        }
        if stripped.contains('/') {
            return Err("Template link contains unexpected extra path segments.".to_string());
        }
        stripped
    } else if had_scheme || trimmed.contains('/') || trimmed.contains('.') {
        return Err(
            "Unsupported template URL. Use a https://discord.new/<code> or https://discord.com/template/<code> link, or a bare template code."
                .to_string(),
        );
    } else {
        trimmed
    };

    if !(4..=64).contains(&code.len())
        || !code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(
            "Invalid template code. Codes must be 4-64 characters using only letters, digits, '-' or '_'."
                .to_string(),
        );
    }

    Ok(code.to_string())
}

fn strip_http_scheme(s: &str) -> (&str, bool) {
    if s.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://")) {
        (s.get(8..).unwrap_or(""), true)
    } else if s.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("http://")) {
        (s.get(7..).unwrap_or(""), true)
    } else {
        (s, false)
    }
}

fn strip_known_template_prefix(s: &str) -> Option<&str> {
    for prefix in [
        "discord.new/",
        "discord.com/template/",
        "discordapp.com/template/",
    ] {
        if s
            .get(..prefix.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
        {
            return s.get(prefix.len()..);
        }
    }
    None
}

/// Parses Discord's `GET /api/v10/guilds/templates/{code}` JSON payload into a
/// normalized [`DiscordTemplateData`].
pub fn parse_discord_template_json(raw_json: &str) -> Result<DiscordTemplateData, String> {
    let raw: RawDiscordTemplate = serde_json::from_str(raw_json)
        .map_err(|e| format!("Failed to parse Discord template JSON: {e}"))?;

    let mut roles: Vec<SnapshotRole> = raw
        .serialized_source_guild
        .roles
        .into_iter()
        .enumerate()
        .map(|(idx, r)| SnapshotRole {
            id: r.id,
            name: r.name,
            color: r.color,
            hoist: r.hoist,
            mentionable: r.mentionable,
            permissions: r.permissions,
            position: r.position.unwrap_or(idx as i64),
            managed: r.managed,
        })
        .collect();
    roles.sort_by(|a, b| a.position.cmp(&b.position).then_with(|| a.id.cmp(&b.id)));

    let everyone_id = roles
        .iter()
        .find(|r| r.name == "@everyone")
        .or_else(|| roles.iter().find(|r| r.id == "0"))
        .map(|r| r.id.clone())
        .unwrap_or_else(|| "0".to_string());

    let mut channels: Vec<SnapshotChannel> = raw
        .serialized_source_guild
        .channels
        .into_iter()
        .filter_map(|ch| {
            let kind = map_channel_type(ch.kind)?;
            let permission_overwrites = ch
                .permission_overwrites
                .into_iter()
                .filter(|ow| ow.kind == 0)
                .map(|ow| PermissionOverwriteData {
                    id: ow.id,
                    kind: ow.kind,
                    allow: ow.allow,
                    deny: ow.deny,
                })
                .collect();

            Some(SnapshotChannel {
                id: ch.id,
                name: ch.name,
                kind,
                parent_id: ch.parent_id,
                position: ch.position,
                topic: ch.topic,
                nsfw: ch.nsfw,
                rate_limit_per_user: ch.rate_limit_per_user,
                bitrate: ch.bitrate,
                user_limit: ch.user_limit,
                permission_overwrites,
            })
        })
        .collect();

    channels.sort_by(|a, b| {
        let a_cat = a.kind != ChannelType::GuildCategory;
        let b_cat = b.kind != ChannelType::GuildCategory;
        a_cat
            .cmp(&b_cat)
            .then_with(|| a.position.cmp(&b.position))
            .then_with(|| a.id.cmp(&b.id))
    });

    Ok(DiscordTemplateData {
        code: raw.code,
        name: raw.name,
        description: raw.description,
        usage_count: raw.usage_count,
        snapshot: GuildSnapshotData {
            guild_id: everyone_id,
            guild_name: raw.serialized_source_guild.name,
            roles,
            channels,
        },
    })
}

fn map_channel_type(kind: u64) -> Option<ChannelType> {
    match kind {
        0 => Some(ChannelType::GuildText),
        2 => Some(ChannelType::GuildVoice),
        4 => Some(ChannelType::GuildCategory),
        5 => Some(ChannelType::GuildNews),
        13 => Some(ChannelType::GuildStageVoice),
        15 => Some(ChannelType::GuildForum),
        16 => Some(ChannelType::GuildMedia),
        _ => None,
    }
}

#[derive(Deserialize)]
struct RawDiscordTemplate {
    code: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    name: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    description: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    usage_count: u64,
    serialized_source_guild: RawSerializedSourceGuild,
}

#[derive(Deserialize)]
struct RawSerializedSourceGuild {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    name: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    roles: Vec<RawTemplateRole>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    channels: Vec<RawTemplateChannel>,
}

#[derive(Deserialize)]
struct RawTemplateRole {
    #[serde(deserialize_with = "deserialize_id")]
    id: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    name: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    color: u32,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    hoist: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    mentionable: bool,
    #[serde(default, deserialize_with = "deserialize_u64_flexible")]
    permissions: u64,
    #[serde(default)]
    position: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    managed: bool,
}

#[derive(Deserialize)]
struct RawTemplateChannel {
    #[serde(deserialize_with = "deserialize_id")]
    id: String,
    #[serde(rename = "type")]
    kind: u64,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    name: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    position: i64,
    #[serde(default, deserialize_with = "deserialize_opt_id")]
    parent_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    topic: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    nsfw: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    rate_limit_per_user: u16,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    bitrate: u32,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    user_limit: u16,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    permission_overwrites: Vec<RawPermissionOverwrite>,
}

#[derive(Deserialize)]
struct RawPermissionOverwrite {
    #[serde(deserialize_with = "deserialize_id")]
    id: String,
    #[serde(rename = "type")]
    kind: u8,
    #[serde(default, deserialize_with = "deserialize_u64_flexible")]
    allow: u64,
    #[serde(default, deserialize_with = "deserialize_u64_flexible")]
    deny: u64,
}

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

fn deserialize_id<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    struct IdVisitor;

    impl<'de> Visitor<'de> for IdVisitor {
        type Value = String;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a string or integer ID")
        }

        fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(value.to_string())
        }

        fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(value)
        }

        fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(value.to_string())
        }

        fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            if value < 0 {
                return Err(E::custom("negative ID is not allowed"));
            }
            Ok(value.to_string())
        }
    }

    deserializer.deserialize_any(IdVisitor)
}

fn deserialize_opt_id<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    struct OptIdVisitor;

    impl<'de> Visitor<'de> for OptIdVisitor {
        type Value = Option<String>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("null, a string ID, or an integer ID")
        }

        fn visit_none<E>(self) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(None)
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(None)
        }

        fn visit_some<D2>(self, deserializer: D2) -> Result<Self::Value, D2::Error>
        where
            D2: Deserializer<'de>,
        {
            deserialize_id(deserializer).map(Some)
        }
    }

    deserializer.deserialize_option(OptIdVisitor)
}

fn deserialize_u64_flexible<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: Deserializer<'de>,
{
    struct U64Visitor;

    impl<'de> Visitor<'de> for U64Visitor {
        type Value = u64;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("a u64 integer, stringified u64, or null")
        }

        fn visit_none<E>(self) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(0)
        }

        fn visit_unit<E>(self) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(0)
        }

        fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            Ok(value)
        }

        fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            u64::try_from(value).map_err(|_| E::custom("negative integer for unsigned bitfield"))
        }

        fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
        where
            E: de::Error,
        {
            if value.is_empty() {
                return Ok(0);
            }
            value
                .parse::<u64>()
                .map_err(|e| E::custom(format!("invalid u64 string: {e}")))
        }
    }

    deserializer.deserialize_any(U64Visitor)
}
