use std::fs::File;
use std::io::{BufRead, BufReader, ErrorKind};
use std::time::Duration;

use thiserror::Error;
use tracing::level_filters::LevelFilter;
use tracing::Level;

const DEFAULT_ENV_FILE: &str = ".env";
const DEFAULT_BOT_NAME: &str = "Kekse";
const DEFAULT_DB_PATH: &str = "./kekse.db";
const DEFAULT_LOG_LEVEL: LogLevel = LogLevel::Info;
const DEFAULT_BAN_EXPIRY_INTERVAL: Duration = Duration::from_secs(15);
const DEFAULT_SESSION_MAX_MESSAGES: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }

    pub fn to_tracing_level(self) -> Level {
        match self {
            Self::Debug => Level::DEBUG,
            Self::Info => Level::INFO,
            Self::Warn => Level::WARN,
            Self::Error => Level::ERROR,
        }
    }

    pub fn to_level_filter(self) -> LevelFilter {
        LevelFilter::from_level(self.to_tracing_level())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub token: String,
    pub bot_name: String,
    pub db_path: String,
    pub log_level: LogLevel,
    pub ban_expiry_interval: Duration,
    pub session_max_messages: usize,
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("DISCORD_TOKEN is required")]
    MissingToken,
    #[error("invalid LOG_LEVEL {0:?}: must be debug, info, warn, or error")]
    InvalidLogLevel(String),
    #[error("invalid {name} {raw:?}: must be a positive duration")]
    InvalidPositiveDuration { name: &'static str, raw: String },
    #[error("invalid {name} {raw:?}: must be a positive integer")]
    InvalidPositiveInt { name: &'static str, raw: String },
    #[error("failed to read env file {path:?}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
}

pub fn load() -> Result<Config, ConfigError> {
    let env_file_raw = env_or_empty("ENV_FILE");
    let env_file = env_file_raw.trim();
    let env_path = if env_file.is_empty() {
        DEFAULT_ENV_FILE
    } else {
        env_file
    };
    load_dot_env(env_path)?;

    let token = env_or_empty("DISCORD_TOKEN").trim().to_string();
    if token.is_empty() {
        return Err(ConfigError::MissingToken);
    }

    let bot_name_raw = env_or_empty("BOT_NAME");
    let bot_name = match bot_name_raw.trim() {
        "" => DEFAULT_BOT_NAME.to_string(),
        v => v.to_string(),
    };

    let db_path_raw = env_or_empty("DB_PATH");
    let db_path = match db_path_raw.trim() {
        "" => DEFAULT_DB_PATH.to_string(),
        v => v.to_string(),
    };

    let log_level = parse_log_level(&env_or_empty("LOG_LEVEL"))?;
    let ban_expiry_interval = parse_positive_duration(
        &env_or_empty("BAN_EXPIRY_INTERVAL"),
        "BAN_EXPIRY_INTERVAL",
        DEFAULT_BAN_EXPIRY_INTERVAL,
    )?;
    let session_max_messages = parse_positive_int(
        &env_or_empty("SESSION_MAX_MESSAGES"),
        "SESSION_MAX_MESSAGES",
        DEFAULT_SESSION_MAX_MESSAGES,
    )?;

    Ok(Config {
        token,
        bot_name,
        db_path,
        log_level,
        ban_expiry_interval,
        session_max_messages,
    })
}

fn env_or_empty(key: &str) -> String {
    std::env::var(key).unwrap_or_default()
}

fn parse_log_level(raw: &str) -> Result<LogLevel, ConfigError> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Ok(DEFAULT_LOG_LEVEL);
    }
    match trimmed.as_str() {
        "debug" => Ok(LogLevel::Debug),
        "info" => Ok(LogLevel::Info),
        "warn" | "warning" => Ok(LogLevel::Warn),
        "error" => Ok(LogLevel::Error),
        _ => Err(ConfigError::InvalidLogLevel(raw.to_string())),
    }
}

fn parse_positive_duration(
    raw: &str,
    name: &'static str,
    fallback: Duration,
) -> Result<Duration, ConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(fallback);
    }
    parse_go_duration(trimmed).ok_or_else(|| ConfigError::InvalidPositiveDuration {
        name,
        raw: raw.to_string(),
    })
}

pub fn parse_go_duration(raw: &str) -> Option<Duration> {
    let mut s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(rest) = s.strip_prefix('+') {
        s = rest;
    } else if s.starts_with('-') {
        return None;
    }
    if s.is_empty() || s == "0" {
        return None;
    }

    let mut total_ns: u128 = 0;
    while !s.is_empty() {
        let mut int_part: u128 = 0;
        let mut has_int = false;
        while let Some(b) = s.bytes().next() {
            if b.is_ascii_digit() {
                has_int = true;
                int_part = int_part.checked_mul(10)?.checked_add((b - b'0') as u128)?;
                s = &s[1..];
            } else {
                break;
            }
        }

        let mut frac_num: u128 = 0;
        let mut frac_scale: u128 = 1;
        let mut has_frac = false;
        if let Some(rest) = s.strip_prefix('.') {
            s = rest;
            while let Some(b) = s.bytes().next() {
                if b.is_ascii_digit() {
                    has_frac = true;
                    if frac_scale < 1_000_000_000 {
                        frac_num = frac_num.checked_mul(10)?.checked_add((b - b'0') as u128)?;
                        frac_scale *= 10;
                    }
                    s = &s[1..];
                } else {
                    break;
                }
            }
        }

        if !has_int && !has_frac {
            return None;
        }

        let (unit_ns, rest) = if let Some(r) = s.strip_prefix("ns") {
            (1u128, r)
        } else if let Some(r) = s.strip_prefix("us") {
            (1_000u128, r)
        } else if let Some(r) = s.strip_prefix("µs") {
            (1_000u128, r)
        } else if let Some(r) = s.strip_prefix("μs") {
            (1_000u128, r)
        } else if let Some(r) = s.strip_prefix("ms") {
            (1_000_000u128, r)
        } else if let Some(r) = s.strip_prefix('s') {
            (1_000_000_000u128, r)
        } else if let Some(r) = s.strip_prefix('m') {
            (60 * 1_000_000_000u128, r)
        } else {
            let r = s.strip_prefix('h')?;
            (3_600 * 1_000_000_000u128, r)
        };
        s = rest;

        let part_ns = int_part
            .checked_mul(unit_ns)?
            .checked_add(frac_num.checked_mul(unit_ns)? / frac_scale)?;
        total_ns = total_ns.checked_add(part_ns)?;
        if total_ns > i64::MAX as u128 {
            return None;
        }
    }

    if total_ns == 0 {
        return None;
    }
    Some(Duration::from_nanos(total_ns as u64))
}

fn parse_positive_int(
    raw: &str,
    name: &'static str,
    fallback: usize,
) -> Result<usize, ConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(fallback);
    }
    match trimmed.parse::<isize>() {
        Ok(n) if n > 0 => Ok(n as usize),
        _ => Err(ConfigError::InvalidPositiveInt {
            name,
            raw: raw.to_string(),
        }),
    }
}

fn load_dot_env(path: &str) -> Result<(), ConfigError> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        Err(err) => {
            return Err(ConfigError::Io {
                path: path.to_string(),
                source: err,
            })
        }
    };

    let reader = BufReader::new(file);
    for line_res in reader.lines() {
        let line = line_res.map_err(|err| ConfigError::Io {
            path: path.to_string(),
            source: err,
        })?;
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let mut val = val.trim();
        if key.is_empty() {
            continue;
        }
        if val.len() >= 2
            && ((val.starts_with('"') && val.ends_with('"'))
                || (val.starts_with('\'') && val.ends_with('\'')))
        {
            val = &val[1..val.len() - 1];
        }
        if std::env::var_os(key).is_none() {
            std::env::set_var(key, val);
        }
    }
    Ok(())
}
