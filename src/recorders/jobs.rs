//! `Recorders\SlowJobs` and `Recorders\Queues`, on the queue worker's `JobProcessed` event.

use laravel::event::Event;
use laravel::queue::events::{JobOutcome, JobProcessed};

use super::{now, should_ignore, should_sample, should_sample_deterministically, threshold};
use crate::Pulse;
use crate::config::{self, QueuesConfig, SlowJobsConfig};

/// `SlowJobs::record()`: each attempt that took longer than the threshold. PHP measures from
/// `JobProcessing` to `JobProcessed`, `JobFailed` or `JobReleasedAfterException`; Laravel Rust's
/// `JobProcessed` follows every attempt and carries its duration.
pub(crate) fn slow_job(event: &JobProcessed) {
    if event.outcome == JobOutcome::Debounced {
        return;
    }
    let config = config::get::<SlowJobsConfig>();
    let timestamp = now();
    let name = event.job.name.clone();
    #[allow(clippy::cast_possible_truncation)]
    let duration = event.duration.as_millis() as i64;
    Pulse::lazy(move || {
        if !should_sample(config.sample_rate)
            || should_ignore(&config.ignore, &name)
            || duration < i64::try_from(threshold(config.threshold, &config.thresholds, &name)).unwrap_or(i64::MAX)
        {
            return;
        }
        Pulse::record("slow_job", name, Some(duration))
            .at(timestamp)
            .max()
            .count();
    });
}

/// The `Queues` type of an attempt's outcome: `processed` for PHP's `JobProcessed`, `released`
/// for `JobReleasedAfterException` and `failed` for `JobFailed`.
pub(crate) const fn queue_type(outcome: JobOutcome) -> Option<&'static str> {
    match outcome {
        JobOutcome::Succeeded | JobOutcome::Released | JobOutcome::Deleted | JobOutcome::MissingModels => {
            Some("processed")
        }
        JobOutcome::Retrying => Some("released"),
        JobOutcome::Failed => Some("failed"),
        _ => None,
    }
}

/// `Queues::record()` for the events Laravel Rust dispatches.
pub(crate) fn queues(event: &JobProcessed) {
    let Some(kind) = queue_type(event.outcome) else { return };
    let config = config::get::<QueuesConfig>();
    let timestamp = now();
    let key = format!("{}:{}", event.job.connection, event.job.queue);
    let id = event.job.id.to_string();
    let name = event.job.name.clone();
    Pulse::lazy(move || {
        if !should_sample_deterministically(config.sample_rate, &id) || should_ignore(&config.ignore, &name) {
            return;
        }
        Pulse::record(kind, key, None).at(timestamp).count().only_buckets();
    });
}

/// Records the attempt and ingests, as PHP does on the worker's `Looping` event.
pub(crate) async fn on_job_processed(event: Event<JobProcessed>) -> laravel::Result<()> {
    if config::get::<SlowJobsConfig>().enabled {
        slow_job(&event);
    }
    if config::get::<QueuesConfig>().enabled {
        queues(&event);
    }
    Pulse::ingest().await;
    Ok(())
}
