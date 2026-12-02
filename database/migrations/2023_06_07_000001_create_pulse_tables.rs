use laravel::db::{AnyTransaction, Driver};

/// `key_hash`: a generated `md5(key)` on MySQL, MariaDB and PostgreSQL, and a plain column that
/// Pulse fills on SQLite, as in PHP.
fn key_hash(table: &mut laravel::db::schema::Blueprint, driver: Driver) {
    match driver {
        Driver::MySql | Driver::MariaDb => {
            table
                .char("key_hash")
                .length(16)
                .charset("binary")
                .virtual_as(laravel::db::raw!("unhex(md5(`key`))"));
        }
        Driver::Postgres => {
            table.uuid("key_hash").stored_as(laravel::db::raw!("md5(\"key\")::uuid"));
        }
        Driver::Sqlite => {
            table.string("key_hash");
        }
    }
}

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    let driver = tx.driver();

    tx.schema()
        .create("pulse_values", |table| {
            table.id();
            table.integer("timestamp").unsigned();
            table.string("type");
            table.medium_text("key");
            key_hash(table, driver);
            table.medium_text("value");

            table.index("timestamp"); // For trimming...
            table.index("type"); // For fast lookups and purging...
            table.unique(["type", "key_hash"]); // For data integrity and upserts...
        })
        .await?;

    tx.schema()
        .create("pulse_entries", |table| {
            table.id();
            table.integer("timestamp").unsigned();
            table.string("type");
            table.medium_text("key");
            key_hash(table, driver);
            table.big_integer("value").nullable();

            table.index("timestamp"); // For trimming...
            table.index("type"); // For purging...
            table.index("key_hash"); // For mapping...
            table.index(["timestamp", "type", "key_hash", "value"]); // For aggregate queries...
        })
        .await?;

    tx.schema()
        .create("pulse_aggregates", |table| {
            table.id();
            table.integer("bucket").unsigned();
            table.medium_integer("period").unsigned();
            table.string("type");
            table.medium_text("key");
            key_hash(table, driver);
            table.string("aggregate");
            table.decimal("value", 20, 2);
            table.integer("count").unsigned().nullable();

            table.unique(["bucket", "period", "type", "aggregate", "key_hash"]); // Force "on duplicate update"...
            table.index(["period", "bucket"]); // For trimming...
            table.index("type"); // For purging...
            table.index(["period", "type", "aggregate", "bucket"]); // For aggregate queries...
        })
        .await?;

    Ok(())
}
