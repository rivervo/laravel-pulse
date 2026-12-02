//! The `pulse:check`, `pulse:work`, `pulse:restart` and `pulse:clear` commands.

use std::time::Duration;

use laravel::cache::Repository;
use laravel::console::{Console, command};
use laravel::time::{SignedDuration, ToSpan as _};

use crate::Pulse;
use crate::config::{self, PulseConfig};
use crate::events::{IsolatedBeat, SharedBeat};

const RESTART_KEY: &str = "laravel:pulse:restart";

/// Pulse's cache store: `CacheStoreResolver::store()`, `PULSE_CACHE_DRIVER` or the default store.
pub(crate) fn cache() -> laravel::Result<Repository> {
    match config::get::<PulseConfig>().cache {
        Some(store) => laravel::cache::store(&store),
        None => laravel::cache::manager().default_store(),
    }
}

async fn last_restart() -> Option<i64> {
    cache().ok()?.get::<i64>(RESTART_KEY).await.ok().flatten()
}

/// Take a snapshot of the current server's pulse
#[command("pulse:check", long_running)]
pub async fn check(
    /// Take a single snapshot
    #[arg(long)]
    once: bool,
) -> laravel::Result<()> {
    let instance = laravel::str::random(16);
    let last_restart = last_restart().await;
    let lock = cache()?.lock("laravel:pulse:check", 1.second());

    loop {
        if last_restart != self::last_restart().await {
            return Ok(());
        }
        let now = laravel::now().timestamp();
        let time = now.as_second();
        if lock.acquire().await.unwrap_or(false) {
            IsolatedBeat { time }.dispatch().await?;
        }
        SharedBeat {
            time,
            instance: instance.clone(),
        }
        .dispatch()
        .await?;
        Pulse::ingest().await;

        if once {
            return Ok(());
        }
        // `Sleep::until($now->addSecond())`.
        let elapsed = laravel::now().timestamp().as_millisecond() - now.as_millisecond();
        let wait = u64::try_from(1000 - elapsed.clamp(0, 1000)).unwrap_or(0);
        tokio::time::sleep(Duration::from_millis(wait)).await;
    }
}

/// Process incoming Pulse data from the ingest stream
#[command("pulse:work", long_running)]
pub async fn work(
    /// Stop when the stream is empty
    #[arg(long)]
    stop_when_empty: bool,
) -> laravel::Result<()> {
    let last_restart = last_restart().await;
    let mut last_trimmed_storage_at = laravel::now().timestamp().as_second() / 60 * 60;

    loop {
        let now = laravel::now().timestamp().as_second();
        if last_restart != self::last_restart().await {
            return Ok(());
        }
        Pulse::digest().await;
        if now - 600 > last_trimmed_storage_at {
            crate::pulse::rescue(Pulse::trim().await);
            last_trimmed_storage_at = now;
        }
        if stop_when_empty {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Restart any running "work" and "check" commands
#[command("pulse:restart")]
pub async fn restart(console: &mut Console) -> laravel::Result<()> {
    cache()?
        .put(
            RESTART_KEY,
            laravel::now().timestamp().as_second(),
            SignedDuration::from_hours(24 * 365 * 5),
        )
        .await?;
    console.info("Broadcasting pulse restart signal.");
    Ok(())
}

/// Delete all Pulse data from storage
#[command("pulse:clear", visible_alias = "pulse:purge")]
pub async fn clear(
    /// Only clear the specified type(s)
    #[arg(long = "type")]
    types: Vec<String>,
    /// Force the operation to run when in production
    #[arg(long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<()> {
    // `ConfirmableTrait::confirmToProceed()`.
    if laravel::config().app.env.is_production() && !force {
        console.warn("Application In Production.");
        if !console
            .confirm("Are you sure you want to run this command?")
            .default(false)
            .await?
        {
            console.warn("Command cancelled.");
            return Err(laravel::Error::msg("Command cancelled."));
        }
    }
    if types.is_empty() {
        Pulse::purge(None).await?;
        console.info("Purging all Pulse data ... DONE");
    } else {
        Pulse::purge(Some(&types)).await?;
        console.info(format!("Purging Pulse data for [{}] ... DONE", types.join(", ")));
    }
    Ok(())
}
