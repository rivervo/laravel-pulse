//! The ingest drivers: `StorageIngest`, `RedisIngest` and `NullIngest`, picked by
//! `PULSE_INGEST_DRIVER`.

use crate::config::{self, PulseConfig};
use crate::entry::Item;

fn driver() -> String {
    config::get::<PulseConfig>().ingest_driver
}

fn unknown(driver: &str) -> laravel::Error {
    laravel::Error::msg(format!("Unknown ingest driver [{driver}]."))
}

/// `Ingest::ingest()`.
pub(crate) async fn ingest(items: Vec<Item>) -> laravel::Result<()> {
    match driver().as_str() {
        "storage" => crate::storage::store(items).await,
        "redis" => redis::ingest(items).await,
        "null" | "" => Ok(()),
        other => Err(unknown(other)),
    }
}

/// `Ingest::trim()`.
pub(crate) async fn trim() -> laravel::Result<()> {
    match driver().as_str() {
        "storage" => crate::storage::trim().await,
        "redis" => redis::trim().await,
        "null" | "" => Ok(()),
        other => Err(unknown(other)),
    }
}

/// `Ingest::digest()`: moves queued items to storage.
pub(crate) async fn digest() -> laravel::Result<usize> {
    match driver().as_str() {
        "redis" => redis::digest().await,
        "storage" | "null" | "" => Ok(0),
        other => Err(unknown(other)),
    }
}

#[cfg(feature = "redis")]
pub(crate) mod redis {
    //! `RedisIngest`: items go to the `laravel:pulse:ingest` stream, and `pulse:work` moves them
    //! to storage.

    use laravel::redis::Connection;

    use crate::config::{self, PulseConfig};
    use crate::entry::Item;

    /// The stream: `RedisIngest::$stream`.
    pub(crate) const STREAM: &str = "laravel:pulse:ingest";

    fn connection() -> laravel::Result<Connection> {
        match config::get::<PulseConfig>().redis_connection {
            Some(name) => laravel::redis::connection(&name),
            None => laravel::redis::default_connection(),
        }
    }

    /// The stream payload of an item.
    pub(crate) fn encode(item: &Item) -> laravel::Result<String> {
        Ok(serde_json::to_string(item)?)
    }

    /// An item back from its stream payload.
    pub(crate) fn decode(payload: &str) -> laravel::Result<Item> {
        Ok(serde_json::from_str(payload)?)
    }

    pub(crate) async fn ingest(items: Vec<Item>) -> laravel::Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let mut connection = connection()?;
        let mut pipe = laravel::redis::client::pipe();
        for item in &items {
            pipe.cmd("XADD")
                .arg(STREAM)
                .arg("*")
                .arg("data")
                .arg(encode(item)?)
                .ignore();
        }
        let () = pipe.query_async(&mut connection).await.map_err(laravel::Error::from)?;
        Ok(())
    }

    pub(crate) async fn trim() -> laravel::Result<()> {
        let keep = config::get::<PulseConfig>().ingest_keep;
        let connection = connection()?;
        let command = connection.command::<i64>("XTRIM").arg(STREAM);
        let command = if let Ok(count) = keep.trim().parse::<u64>() {
            command.arg("MAXLEN").arg("~").arg(count)
        } else {
            let keep = crate::storage::parse_interval(&keep).unwrap_or(std::time::Duration::from_secs(7 * 86_400));
            let now = laravel::now().timestamp().as_millisecond();
            let keep = i64::try_from(keep.as_millis()).unwrap_or(i64::MAX);
            command.arg("MINID").arg("~").arg(now - keep)
        };
        command.await?;
        Ok(())
    }

    pub(crate) async fn digest() -> laravel::Result<usize> {
        let chunk = config::get::<PulseConfig>().redis_chunk.max(1);
        let connection = connection()?;
        let mut total = 0;
        loop {
            let entries: Vec<(String, Vec<(String, String)>)> = connection
                .command("XRANGE")
                .arg(STREAM)
                .arg("-")
                .arg("+")
                .arg("COUNT")
                .arg(chunk)
                .await?;
            if entries.is_empty() {
                return Ok(total);
            }
            let ids: Vec<String> = entries.iter().map(|(id, _)| id.clone()).collect();
            let items = entries
                .iter()
                .filter_map(|(_, fields)| fields.iter().find(|(field, _)| field == "data"))
                .map(|(_, payload)| decode(payload))
                .collect::<laravel::Result<Vec<Item>>>()?;
            crate::storage::store(items).await?;
            let _: i64 = connection.command("XDEL").arg(STREAM).arg(&ids).await?;
            total += entries.len();
            if entries.len() < chunk {
                return Ok(total);
            }
        }
    }
}

#[cfg(all(test, feature = "redis"))]
mod tests {
    use crate::entry::{Entry, Item, Value};

    #[test]
    fn stream_payloads_round_trip() {
        let mut entry = Entry::new(946_728_000, "slow_job", "App\\Jobs\\Sync", Some(1500));
        entry.aggregations = vec![crate::Aggregate::Max, crate::Aggregate::Count];
        entry.only_buckets = true;
        for item in [
            Item::Entry(entry),
            Item::Value(Value::new(946_728_000, "system", "web", "{}")),
        ] {
            let payload = super::redis::encode(&item).unwrap();
            assert_eq!(super::redis::decode(&payload).unwrap(), item);
        }
    }
}

#[cfg(not(feature = "redis"))]
mod redis {
    use crate::entry::Item;

    fn missing() -> laravel::Error {
        laravel::Error::msg("The redis ingest driver needs the `redis` feature of `laravel-pulse`.")
    }

    pub(crate) async fn ingest(_items: Vec<Item>) -> laravel::Result<()> {
        Err(missing())
    }

    pub(crate) async fn trim() -> laravel::Result<()> {
        Err(missing())
    }

    pub(crate) async fn digest() -> laravel::Result<usize> {
        Err(missing())
    }
}
