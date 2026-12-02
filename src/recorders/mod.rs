//! The recorders, and the helpers they share: `Concerns\Sampling`, `Ignores` and `Thresholds`.

pub(crate) mod exceptions;
pub(crate) mod jobs;
pub(crate) mod queries;
pub(crate) mod requests;
pub(crate) mod servers;

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

use fancy_regex::Regex;
use laravel::lottery::Lottery;

/// Compiles a PHP regular expression with its delimiters and flags, such as `/^Package/i` or
/// `#^/api#`, once.
pub(crate) fn php_regex(pattern: &str) -> Option<Regex> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<Regex>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    let mut cache = cache.lock().unwrap_or_else(PoisonError::into_inner);
    cache
        .entry(pattern.to_owned())
        .or_insert_with(|| compile(pattern))
        .clone()
}

fn compile(pattern: &str) -> Option<Regex> {
    let pattern = pattern.trim_start();
    let open = pattern.chars().next()?;
    if open.is_alphanumeric() || open == '\\' {
        return None;
    }
    let close = match open {
        '(' => ')',
        '{' => '}',
        '[' => ']',
        '<' => '>',
        other => other,
    };
    let body_start = open.len_utf8();
    let end = pattern.rfind(close).filter(|end| *end >= body_start)?;
    let body = &pattern[body_start..end];
    let mut flags = String::new();
    for flag in pattern[end + close.len_utf8()..].chars() {
        match flag {
            'i' | 'm' | 's' | 'x' => flags.push(flag),
            // UTF-8 is how Rust matches already.
            'u' | 'D' => {}
            _ => return None,
        }
    }
    let source = if flags.is_empty() {
        body.to_owned()
    } else {
        format!("(?{flags}){body}")
    };
    Regex::new(&source).ok()
}

/// Whether a PHP regular expression matches: `preg_match()`.
pub(crate) fn matches(pattern: &str, value: &str) -> bool {
    php_regex(pattern).is_some_and(|regex| regex.is_match(value).unwrap_or(false))
}

/// `Ignores::shouldIgnore()`.
pub(crate) fn should_ignore(ignore: &[String], value: &str) -> bool {
    ignore.iter().any(|pattern| matches(pattern, value))
}

/// `Thresholds::threshold()`: the first custom threshold whose pattern matches, or the default.
pub(crate) fn threshold(default: u64, thresholds: &[(String, u64)], key: &str) -> u64 {
    thresholds
        .iter()
        .find(|(pattern, _)| pattern != "default" && matches(pattern, key))
        .map_or_else(
            || {
                thresholds
                    .iter()
                    .find(|(pattern, _)| pattern == "default")
                    .map_or(default, |(_, threshold)| *threshold)
            },
            |(_, threshold)| *threshold,
        )
}

/// `Sampling::shouldSample()`: a lottery with the sample rate as odds.
pub(crate) fn should_sample(rate: f64) -> bool {
    const OUT_OF: u32 = 1_000_000;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let wins = (rate.clamp(0.0, 1.0) * f64::from(OUT_OF)).round() as u32;
    Lottery::odds(wins, OUT_OF).draw()
}

/// `Sampling::shouldSampleDeterministically()`: the same answer for the same seed, such as a
/// job's id, so all of a job's events are sampled together.
pub(crate) fn should_sample_deterministically(rate: f64, seed: &str) -> bool {
    let digest = md5::compute(seed.as_bytes()).0;
    #[allow(clippy::cast_precision_loss)]
    let value = u128::from_be_bytes(digest) as f64 / 2f64.powi(128);
    value <= rate
}

/// `json_encode()` of a list, escaping `/` and non-ASCII characters as PHP does, so keys match
/// the keys PHP writes.
pub(crate) fn php_json(values: &[Option<&str>]) -> String {
    let json = serde_json::to_string(values).unwrap_or_else(|_| "[]".to_owned());
    let mut out = String::with_capacity(json.len());
    for character in json.chars() {
        match character {
            '/' => out.push_str("\\/"),
            character if !character.is_ascii() => {
                let mut units = [0u16; 2];
                for unit in character.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
            character => out.push(character),
        }
    }
    out
}

/// A source file's path from the application's directory, with the line: `formatLocation()`.
pub(crate) fn format_location(file: &str, line: u32) -> String {
    let base = laravel::config().app.base_path.to_string_lossy().into_owned();
    let file = file
        .strip_prefix(&format!("{}/", base.trim_end_matches('/')))
        .unwrap_or(file);
    format!("{file}:{line}")
}

/// Seconds since the epoch.
pub(crate) fn now() -> i64 {
    laravel::now().timestamp().as_second()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compiles_php_patterns() {
        assert!(matches(r#"/(["`])pulse_[\w]+?\1/"#, "select * from \"pulse_entries\""));
        assert!(!matches(r#"/(["`])pulse_[\w]+?\1/"#, "select * from \"users\""));
        assert!(matches("#^/telescope#", "/telescope/requests"));
        assert!(matches("/^app\\\\/i", "APP\\Jobs"));
        assert!(!matches("no delimiters", "no delimiters"));
    }

    #[test]
    fn thresholds_by_pattern() {
        let custom = vec![("#^/admin#".to_owned(), 500), ("default".to_owned(), 2000)];
        assert_eq!(threshold(1000, &custom, "/admin/users"), 500);
        assert_eq!(threshold(1000, &custom, "/users"), 2000);
        assert_eq!(threshold(1000, &[], "/users"), 1000);
    }

    #[test]
    fn encodes_json_like_php() {
        assert_eq!(
            php_json(&[Some("GET"), Some("/users/{user}"), None]),
            r#"["GET","\/users\/{user}",null]"#
        );
        assert_eq!(php_json(&[Some("\u{e9}")]), "[\"\\u00e9\"]");
    }

    #[test]
    fn samples_deterministically() {
        assert!(should_sample_deterministically(1.0, "anything"));
        assert!(!should_sample_deterministically(0.0, "anything"));
        let first = should_sample_deterministically(0.5, "job-1");
        assert_eq!(first, should_sample_deterministically(0.5, "job-1"));
    }
}
