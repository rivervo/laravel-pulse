//! `Recorders\Exceptions`: every reported error, by type and location.

use super::{format_location, now, php_json, should_ignore, should_sample};
use crate::Pulse;
use crate::config::{self, ExceptionsConfig};

/// `Exceptions::record()`: called for each reported error, and by
/// [`Pulse::report`](crate::Pulse::report).
pub(crate) fn record(error: &laravel::Error) {
    let config = config::get::<ExceptionsConfig>();
    if !config.enabled {
        return;
    }
    let timestamp = now();
    let class = error.type_name().to_owned();
    let location = config.location.then(|| {
        error.location().map_or_else(
            || "unknown".to_owned(),
            |location| format_location(location.file(), location.line()),
        )
    });
    Pulse::lazy(move || {
        if !should_sample(config.sample_rate) || should_ignore(&config.ignore, &class) {
            return;
        }
        Pulse::record(
            "exception",
            php_json(&[Some(&class), location.as_deref()]),
            Some(timestamp),
        )
        .at(timestamp)
        .max()
        .count();
    });
}
