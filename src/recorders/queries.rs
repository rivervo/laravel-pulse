//! `Recorders\SlowQueries`: queries slower than the threshold, by SQL and call site.

use laravel::db::QueryInfo;

use super::{format_location, php_json, should_ignore, should_sample, threshold};
use crate::Pulse;
use crate::config::{self, SlowQueriesConfig};

/// `Str::limit()`: the first `limit` characters and `...`.
fn limit(value: &str, limit: usize) -> String {
    if value.chars().count() <= limit {
        return value.to_owned();
    }
    let cut: String = value.chars().take(limit).collect();
    format!("{}...", cut.trim_end())
}

/// `SlowQueries::record()`: called for each query the application runs.
pub(crate) fn record(query: &QueryInfo) {
    if crate::pulse::ignoring() {
        return;
    }
    let config = config::get::<SlowQueriesConfig>();
    let timestamp_ms = laravel::now().timestamp().as_millisecond();
    #[allow(clippy::cast_possible_truncation)]
    let duration = query.elapsed.as_millis() as i64;
    let sql = query.sql.clone();
    let location = config
        .location
        .then(|| format_location(query.location.file(), query.location.line()));
    Pulse::lazy(move || {
        if !should_sample(config.sample_rate)
            || should_ignore(&config.ignore, &sql)
            || duration < i64::try_from(threshold(config.threshold, &config.thresholds, &sql)).unwrap_or(i64::MAX)
        {
            return;
        }
        let sql = match config.max_query_length {
            Some(max) if max > 0 => limit(&sql, max),
            _ => sql,
        };
        Pulse::record(
            "slow_query",
            php_json(&[Some(&sql), location.as_deref()]),
            Some(duration),
        )
        .at((timestamp_ms - duration) / 1000)
        .max()
        .count();
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn limits_like_str_limit() {
        assert_eq!(super::limit("select * from users", 6), "select...");
        assert_eq!(super::limit("select", 6), "select");
    }
}
