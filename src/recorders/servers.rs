//! `Recorders\Servers`: CPU, memory and disk usage, every 15 seconds of `pulse:check`.

use std::sync::{Mutex, OnceLock, PoisonError};

use laravel::event::Event;
use serde_json::json;
use sysinfo::{Disks, System};

use crate::config::{self, ServersConfig};
use crate::events::SharedBeat;
use crate::{Pulse, pulse};

fn system() -> &'static Mutex<Option<System>> {
    static SYSTEM: OnceLock<Mutex<Option<System>>> = OnceLock::new();
    SYSTEM.get_or_init(Mutex::default)
}

/// The shared `System`, created on first use; `None` while sysinfo can't read this system, which
/// then reports zero usage.
fn shared(system: &mut Option<System>) -> Option<&mut System> {
    if system.is_none() {
        *system = System::new().ok();
    }
    system.as_mut()
}

/// The CPU usage in percent, measured since the last call.
async fn cpu() -> i64 {
    if let Some(detect) =
        pulse::state().and_then(|state| state.detect_cpu.lock().unwrap_or_else(PoisonError::into_inner).clone())
    {
        return detect();
    }
    let first = {
        let mut system = system().lock().unwrap_or_else(PoisonError::into_inner);
        let first = system.is_none();
        let Some(system) = shared(&mut system) else {
            return 0;
        };
        system.refresh_cpu_usage();
        first
    };
    if first {
        tokio::time::sleep(sysinfo::MINIMUM_CPU_UPDATE_INTERVAL).await;
    }
    let mut system = system().lock().unwrap_or_else(PoisonError::into_inner);
    let Some(system) = shared(&mut system) else {
        return 0;
    };
    if first {
        system.refresh_cpu_usage();
    }
    #[allow(clippy::cast_possible_truncation)]
    let usage = system.global_cpu_usage() as i64;
    usage
}

/// The total and used memory in megabytes; used is total less available, as PHP reads
/// `MemAvailable` on Linux.
fn memory() -> (i64, i64) {
    if let Some(detect) = pulse::state().and_then(|state| {
        state
            .detect_memory
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }) {
        return detect();
    }
    let mut system = system().lock().unwrap_or_else(PoisonError::into_inner);
    let Some(system) = shared(&mut system) else {
        return (0, 0);
    };
    system.refresh_memory();
    let total = i64::try_from(system.total_memory() / 1024 / 1024).unwrap_or(i64::MAX);
    let available = i64::try_from(system.available_memory() / 1024 / 1024).unwrap_or(0);
    (total, total - available)
}

/// The total and used megabytes of the disk holding each directory: `disk_total_space()` and
/// `disk_free_space()`. Directories that don't exist are left out.
fn storage(directories: &[String]) -> Vec<serde_json::Value> {
    let Ok(disks) = Disks::new_with_refreshed_list() else {
        return Vec::new();
    };
    directories
        .iter()
        .filter_map(|directory| {
            let path = std::fs::canonicalize(directory).ok()?;
            let disk = disks
                .iter()
                .filter(|disk| path.starts_with(disk.mount_point()))
                .max_by_key(|disk| disk.mount_point().as_os_str().len())?;
            #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
            let total = (disk.total_space() as f64 / 1024.0 / 1024.0).round() as i64;
            #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
            let used = (total as f64 - disk.available_space() as f64 / 1024.0 / 1024.0).round() as i64;
            Some(json!({ "directory": directory, "total": total, "used": used }))
        })
        .collect()
}

/// `Str::slug()` of the server's name: `_` and whitespace become `-`, `@` becomes `-at-`, and
/// other characters that aren't letters, digits or `-` are dropped, so `web.example.com` is
/// `webexamplecom` as in PHP.
pub(crate) fn slug(name: &str) -> String {
    let name = name.replace('_', "-").replace('@', "-at-").to_lowercase();
    let kept: String = name
        .chars()
        .filter(|character| *character == '-' || character.is_alphanumeric() || character.is_whitespace())
        .collect();
    let mut slug = String::new();
    for character in kept.chars() {
        if character == '-' || character.is_whitespace() {
            if !slug.ends_with('-') {
                slug.push('-');
            }
        } else {
            slug.push(character);
        }
    }
    slug.trim_matches('-').to_owned()
}

/// `Throttling::throttle()`: whether `key` ran within the last `seconds` on this instance, and if
/// not, remembers that it runs now.
pub(crate) async fn throttle(instance: Option<&str>, key: &str, seconds: i64, time: i64) -> bool {
    let key = match instance {
        Some(instance) => format!("laravel:pulse:throttle:{instance}:{key}"),
        None => format!("laravel:pulse:throttle:{key}"),
    };
    let Ok(cache) = crate::commands::cache() else {
        return false;
    };
    if let Ok(Some(last)) = cache.get::<i64>(&key).await
        && last + seconds > time
    {
        return true;
    }
    let _ = cache
        .put(&key, time, laravel::time::SignedDuration::from_secs(seconds))
        .await;
    false
}

/// `Servers::record()`: listens to [`SharedBeat`].
pub(crate) async fn record(event: Event<SharedBeat>) -> laravel::Result<()> {
    if throttle(
        Some(&event.instance),
        "Laravel\\Pulse\\Recorders\\Servers",
        15,
        event.time,
    )
    .await
    {
        return Ok(());
    }
    let config = config::get::<ServersConfig>();
    let server = config
        .server_name
        .clone()
        .or_else(|| System::host_name().ok())
        .unwrap_or_else(|| "localhost".to_owned());
    let slug = slug(&server);
    let (memory_total, memory_used) = memory();
    let cpu = cpu().await;

    Pulse::record("cpu", slug.clone(), Some(cpu))
        .at(event.time)
        .avg()
        .only_buckets();
    Pulse::record("memory", slug.clone(), Some(memory_used))
        .at(event.time)
        .avg()
        .only_buckets();
    let system = json!({
        "name": server,
        "cpu": cpu,
        "memory_used": memory_used,
        "memory_total": memory_total,
        "storage": storage(&config.directories),
    });
    Pulse::set("system", slug, system.to_string()).at(event.time);
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn slugs_like_str_slug() {
        assert_eq!(super::slug("Web Server.01"), "web-server01");
        assert_eq!(super::slug("host.example.com"), "hostexamplecom");
        assert_eq!(super::slug("  db_1  "), "db-1");
    }
}
