//! A port of the PHP package's tests, where they map: the database storage and its aggregates,
//! `Pulse` itself, the request, query, exception and server recorders, the commands and the
//! dashboard.

use std::time::Duration;

use laravel::auth::{Authenticatable, RememberToken};
use laravel::db;
use laravel::hash::PasswordHash;
use laravel::model::{self, create, model};
use laravel::routing::Params;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use laravel_pulse::{Aggregate, Pulse, PulseServiceProvider};

#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub email: String,
    #[serde(skip)]
    pub password: PasswordHash,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

async fn log_in(auth: laravel::auth::Auth<User>, Params(id): Params<i64>) -> laravel::Result<&'static str> {
    let user = User::query().find_or_fail(id).await?;
    auth.login(&user).await?;
    Ok("logged in")
}

async fn users() -> laravel::Result<String> {
    let count = User::query().count().await?;
    Ok(format!("{count} users"))
}

async fn fail() -> laravel::Result<String> {
    Err(laravel::Error::msg("Something broke"))
}

/// The provider, whose `viewPulse` gate allows requests with the `header` header.
fn provider(header: &'static str) -> PulseServiceProvider {
    PulseServiceProvider::new()
        .user::<User>()
        .gate(move |request| Box::pin(async move { request.headers.contains_key(header) }))
        .detect_cpu_using(|| 42)
        .detect_memory_using(|| (8192, 2048))
}

/// Sets the request's CSP nonce from an `x-csp-nonce` header, as an application's CSP middleware
/// would.
#[derive(Debug, Clone, Copy)]
struct CspNonce;

impl laravel::http::Middleware for CspNonce {
    async fn handle(
        &self,
        request: laravel::http::Request,
        next: laravel::http::Next,
    ) -> laravel::Result<laravel::http::Response> {
        if let Some(nonce) = request.header("x-csp-nonce") {
            laravel::view::use_csp_nonce(nonce.to_owned());
        }
        Ok(next.run(request).await)
    }
}

fn configure(envs: &[(&str, &str)]) -> Application {
    configure_gated(envs, "x-pulse")
}

laravel::db::migrations!(fn migrations = "tests/database/migrations");

fn configure_gated(envs: &[(&str, &str)], header: &'static str) -> Application {
    let mut all = vec![
        ("DATABASE_URL", "sqlite::memory:"),
        ("APP_URL", "http://localhost"),
        ("APP_NAME", "Rivervo"),
        ("APP_KEY", "base64:2fl+Ktvkfl+Fuz4Qp/A75G2RTiWVA/ZoKZvp6fiiM10="),
        ("CACHE_STORE", "memory"),
        ("PULSE_SERVER_NAME", "Web Server 1"),
    ];
    all.extend_from_slice(envs);
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs(all.into_iter().map(|(key, value)| (key.to_owned(), value.to_owned())))
        .with_providers(|providers| {
            providers.add(provider(header));
        })
        .with_middleware(|middleware, _| {
            middleware.append(CspNonce);
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/login/{id}", log_in);
                route.get("/users", users);
                route.get("/fail", fail);
            });
        })
        .with_migrations(migrations())
        .refresh_database()
        .create()
}

fn app() -> Application {
    configure(&[])
}

fn slow_app() -> Application {
    configure(&[
        ("PULSE_SLOW_REQUESTS_THRESHOLD", "0"),
        ("PULSE_SLOW_QUERIES_THRESHOLD", "0"),
    ])
}

/// 2000-01-01 12:00:00 UTC, PHP tests' `Carbon::setTestNow('2000-01-01 12:00:00')`.
const NOON: i64 = 946_728_000;

fn at(app: &Application, timestamp: i64) {
    app.travel_to(Timestamp::from_second(timestamp).expect("a timestamp"));
}

#[derive(Debug, PartialEq, db::FromRow)]
struct AggregateRow {
    r#type: String,
    period: i64,
    aggregate: String,
    key: String,
    value: f64,
}

async fn aggregates(filter: &str) -> Vec<AggregateRow> {
    let sql = format!(
        "select type, period, aggregate, key, cast(value as real) as value from pulse_aggregates {filter} order by period, aggregate, key"
    );
    Pulse::ignore(async {
        db::default_connection()
            .unwrap()
            .query(db::sqlx::AssertSqlSafe(sql))
            .select_as::<AggregateRow>()
            .await
            .unwrap()
    })
    .await
}

async fn entries() -> Vec<(String, String, Option<i64>)> {
    Pulse::ignore(async {
        db::query!("select type, key, value from pulse_entries order by id")
            .select_as::<(String, String, Option<i64>)>()
            .await
            .unwrap()
    })
    .await
}

#[laravel::test(app = app)]
async fn aggregation(app: Application) {
    Pulse::record("type", "key1", Some(200)).count().min().max().sum().avg();
    Pulse::record("type", "key1", Some(100)).count().min().max().sum().avg();
    Pulse::record("type", "key2", Some(400)).count().min().max().sum().avg();
    assert_eq!(Pulse::ingest().await, 3);

    assert_eq!(
        entries().await,
        vec![
            ("type".to_owned(), "key1".to_owned(), Some(200)),
            ("type".to_owned(), "key1".to_owned(), Some(100)),
            ("type".to_owned(), "key2".to_owned(), Some(400)),
        ]
    );
    let rows = aggregates("").await;
    assert_eq!(rows.len(), 40, "2 keys * 5 aggregates * 4 periods");
    for (index, period) in [60, 360, 1440, 10080].into_iter().enumerate() {
        let expected = [
            ("avg", "key1", 150.0),
            ("avg", "key2", 400.0),
            ("count", "key1", 2.0),
            ("count", "key2", 1.0),
            ("max", "key1", 200.0),
            ("max", "key2", 400.0),
            ("min", "key1", 100.0),
            ("min", "key2", 400.0),
            ("sum", "key1", 300.0),
            ("sum", "key2", 400.0),
        ];
        for (offset, (aggregate, key, value)) in expected.into_iter().enumerate() {
            let row = &rows[index * 10 + offset];
            assert_eq!(
                (row.period, row.aggregate.as_str(), row.key.as_str(), row.value),
                (period, aggregate, key, value)
            );
        }
    }

    Pulse::record("type", "key1", Some(600)).count().min().max().sum().avg();
    Pulse::ingest().await;

    assert_eq!(entries().await.len(), 4);
    let rows = aggregates("where period = 60").await;
    let values: Vec<(&str, &str, f64)> = rows
        .iter()
        .map(|row| (row.aggregate.as_str(), row.key.as_str(), row.value))
        .collect();
    assert_eq!(
        values,
        vec![
            ("avg", "key1", 300.0),
            ("avg", "key2", 400.0),
            ("count", "key1", 3.0),
            ("count", "key2", 1.0),
            ("max", "key1", 600.0),
            ("max", "key2", 400.0),
            ("min", "key1", 100.0),
            ("min", "key2", 400.0),
            ("sum", "key1", 900.0),
            ("sum", "key2", 400.0),
        ]
    );
    let _ = app;
}

#[laravel::test(app = app)]
async fn combines_duplicate_aggregates_before_upserting(app: Application) {
    Pulse::record("count", "key1", None).count();
    Pulse::record("count", "key1", None).count();
    Pulse::record("count", "key1", None).count();
    Pulse::record("count", "key2", None).count();
    for value in [200, 100, 300] {
        Pulse::record("min", "key1", Some(value)).min();
        Pulse::record("max", "key1", Some(value)).max();
        Pulse::record("sum", "key1", Some(value)).sum();
        Pulse::record("avg", "key1", Some(value)).avg();
    }
    Pulse::ingest().await;

    let values: Vec<(String, String, f64)> = aggregates("where period = 60")
        .await
        .into_iter()
        .map(|row| (row.r#type, row.key, row.value))
        .collect();
    assert!(values.contains(&("count".to_owned(), "key1".to_owned(), 3.0)));
    assert!(values.contains(&("count".to_owned(), "key2".to_owned(), 1.0)));
    assert!(values.contains(&("min".to_owned(), "key1".to_owned(), 100.0)));
    assert!(values.contains(&("max".to_owned(), "key1".to_owned(), 300.0)));
    assert!(values.contains(&("sum".to_owned(), "key1".to_owned(), 600.0)));
    assert!(values.contains(&("avg".to_owned(), "key1".to_owned(), 200.0)));
    let counts: Vec<Option<i64>> = Pulse::ignore(async {
        db::query!("select count from pulse_aggregates where type = 'avg' and period = 60")
            .select_as::<(Option<i64>,)>()
            .await
            .unwrap()
            .into_iter()
            .map(|(count,)| count)
            .collect()
    })
    .await;
    assert_eq!(counts, vec![Some(3)]);
    let _ = app;
}

#[laravel::test(app = app)]
async fn one_or_more_aggregates_for_a_single_type(app: Application) {
    // Outside of the window...
    at(&app, NOON);
    Pulse::record("slow_request", "GET /foo", Some(100))
        .min()
        .max()
        .sum()
        .avg()
        .count();
    Pulse::record("slow_request", "GET /bar", Some(200))
        .min()
        .max()
        .sum()
        .avg()
        .count();
    // The tail...
    at(&app, NOON + 1);
    for value in [100, 200, 300, 400] {
        Pulse::record("slow_request", "GET /foo", Some(value))
            .min()
            .max()
            .sum()
            .avg()
            .count();
    }
    for value in [200, 400, 600] {
        Pulse::record("slow_request", "GET /bar", Some(value))
            .min()
            .max()
            .sum()
            .avg()
            .count();
    }
    // The current buckets...
    at(&app, NOON + 59 * 60);
    for value in [100, 200, 300, 400] {
        Pulse::record("slow_request", "GET /foo", Some(value))
            .min()
            .max()
            .sum()
            .avg()
            .count();
    }
    for value in [200, 400, 600] {
        Pulse::record("slow_request", "GET /bar", Some(value))
            .min()
            .max()
            .sum()
            .avg()
            .count();
    }
    Pulse::ingest().await;
    at(&app, NOON + 3600);

    let hour = Duration::from_secs(3600);
    let results = Pulse::aggregate("slow_request", &[Aggregate::Count], hour, None, "desc", 101)
        .await
        .unwrap();
    let counts: Vec<(Option<String>, Option<f64>)> = results.iter().map(|row| (row.key.clone(), row.count)).collect();
    assert_eq!(
        counts,
        vec![
            (Some("GET /foo".to_owned()), Some(8.0)),
            (Some("GET /bar".to_owned()), Some(6.0))
        ]
    );

    let results = Pulse::aggregate(
        "slow_request",
        &[
            Aggregate::Min,
            Aggregate::Max,
            Aggregate::Sum,
            Aggregate::Avg,
            Aggregate::Count,
        ],
        hour,
        None,
        "desc",
        101,
    )
    .await
    .unwrap();
    assert_eq!(results[0].key.as_deref(), Some("GET /bar"));
    assert_eq!(
        (
            results[0].min,
            results[0].max,
            results[0].sum,
            results[0].avg,
            results[0].count
        ),
        (Some(200.0), Some(600.0), Some(2400.0), Some(400.0), Some(6.0))
    );
    assert_eq!(results[1].key.as_deref(), Some("GET /foo"));
    assert_eq!(
        (
            results[1].min,
            results[1].max,
            results[1].sum,
            results[1].avg,
            results[1].count
        ),
        (Some(100.0), Some(400.0), Some(2000.0), Some(250.0), Some(8.0))
    );
}

#[laravel::test(app = app)]
async fn one_aggregate_for_multiple_types_per_key(app: Application) {
    at(&app, NOON);
    for (kind, key) in [
        ("cache_hit", "flight:*"),
        ("cache_hit", "user:*"),
        ("cache_miss", "flight:*"),
        ("cache_miss", "user:*"),
    ] {
        Pulse::record(kind, key, None).count();
    }
    for time in [NOON + 1, NOON + 3599] {
        at(&app, time);
        for (kind, key, times) in [
            ("cache_hit", "flight:*", 4),
            ("cache_miss", "flight:*", 3),
            ("cache_hit", "user:*", 2),
            ("cache_miss", "user:*", 1),
        ] {
            for _ in 0..times {
                Pulse::record(kind, key, None).count();
            }
        }
    }
    Pulse::ingest().await;
    at(&app, NOON + 3600);

    let results = Pulse::aggregate_types(
        &["cache_hit", "cache_miss"],
        Aggregate::Count,
        Duration::from_secs(3600),
        None,
        "desc",
        101,
    )
    .await
    .unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].key.as_deref(), Some("flight:*"));
    assert_eq!(results[0].types["cache_hit"], Some(8.0));
    assert_eq!(results[0].types["cache_miss"], Some(6.0));
    assert_eq!(results[1].key.as_deref(), Some("user:*"));
    assert_eq!(results[1].types["cache_hit"], Some(4.0));
    assert_eq!(results[1].types["cache_miss"], Some(2.0));
}

#[laravel::test(app = app)]
async fn total_aggregates(app: Application) {
    at(&app, NOON);
    Pulse::record("cache_hit", "flight:*", None).count();
    Pulse::record("cache_hit", "flight:*", None).count();
    Pulse::record("cache_miss", "flight:*", None).count();
    for time in [
        NOON + 1,
        NOON + 2,
        NOON + 3,
        NOON + 59 * 60,
        NOON + 59 * 60 + 10,
        NOON + 59 * 60 + 20,
    ] {
        at(&app, time);
        Pulse::record("cache_hit", "flight:*", None).count();
        Pulse::record("cache_hit", "flight:*", None).count();
        Pulse::record("cache_miss", "flight:*", None).count();
    }
    Pulse::ingest().await;
    at(&app, NOON + 3600);

    let hour = Duration::from_secs(3600);
    assert_eq!(
        Pulse::aggregate_total("cache_hit", Aggregate::Count, hour)
            .await
            .unwrap(),
        12.0
    );
    let totals = Pulse::aggregate_totals(&["cache_hit", "cache_miss"], Aggregate::Count, hour)
        .await
        .unwrap();
    assert_eq!(totals["cache_hit"], 12.0);
    assert_eq!(totals["cache_miss"], 6.0);
}

#[laravel::test(app = app)]
async fn collapses_values_with_the_same_key(app: Application) {
    Pulse::set("read_counter", "post:321", "123");
    Pulse::set("read_counter", "post:321", "234");
    Pulse::set("read_counter", "post:321", "345");
    Pulse::ingest().await;
    Pulse::set("read_counter", "post:321", "456");
    Pulse::ingest().await;

    let values = Pulse::values("read_counter", None).await.unwrap();
    assert_eq!(values.len(), 1);
    assert_eq!(values["post:321"].value, "456");
    let _ = app;
}

#[laravel::test(app = app)]
async fn graphs_buckets_of_the_period(app: Application) {
    at(&app, NOON + 30 * 60);
    Pulse::record("cpu", "web", Some(40)).avg().only_buckets();
    Pulse::record("cpu", "web", Some(60)).avg().only_buckets();
    Pulse::ingest().await;
    assert!(entries().await.is_empty(), "only buckets");

    let graph = Pulse::graph(&["cpu", "memory"], Aggregate::Avg, Duration::from_secs(3600))
        .await
        .unwrap();
    let web = &graph["web"];
    assert_eq!(web["cpu"].len(), 60);
    assert_eq!(web["memory"].len(), 60);
    assert_eq!(web["cpu"]["2000-01-01 12:30:00"], Some(50.0));
    assert_eq!(web["cpu"].values().flatten().count(), 1);
}

#[laravel::test(app = app)]
async fn trims_and_purges(app: Application) {
    at(&app, NOON);
    Pulse::record("foo", "bar", Some(1)).count();
    Pulse::set("system", "web", "{}");
    Pulse::ingest().await;
    at(&app, NOON + 3600);
    Pulse::record("baz", "bar", Some(1)).count();
    Pulse::ingest().await;

    // An hour later, the 1 hour buckets of noon are gone, and the entries are kept for 7 days.
    Pulse::trim().await.unwrap();
    let periods: Vec<i64> = aggregates("where type = 'foo'")
        .await
        .iter()
        .map(|row| row.period)
        .collect();
    assert_eq!(periods, vec![360, 1440, 10080]);
    assert_eq!(entries().await.len(), 2);

    at(&app, NOON + 8 * 86_400);
    Pulse::trim().await.unwrap();
    assert!(entries().await.is_empty());
    assert!(Pulse::values("system", None).await.unwrap().is_empty());

    at(&app, NOON);
    Pulse::record("foo", "bar", Some(1)).count();
    Pulse::record("baz", "bar", Some(1)).count();
    Pulse::ingest().await;
    Pulse::purge(Some(&["foo".to_owned()])).await.unwrap();
    assert_eq!(entries().await, vec![("baz".to_owned(), "bar".to_owned(), Some(1))]);
    Pulse::purge(None).await.unwrap();
    assert!(entries().await.is_empty());
}

#[laravel::test(app = app)]
async fn filters_ignores_and_stops_recording(app: Application) {
    Pulse::filter(|item| item.key() != "secret");
    Pulse::record("type", "secret", None).count();
    Pulse::record("type", "public", None).count();
    Pulse::ignore(async {
        Pulse::record("type", "ignored", None).count();
    })
    .await;
    Pulse::stop_recording();
    Pulse::record("type", "stopped", None).count();
    Pulse::start_recording();
    Pulse::lazy(|| {
        Pulse::record("type", "lazy", None).count();
    });
    assert!(Pulse::wants_ingesting());
    assert_eq!(Pulse::ingest().await, 2);
    let keys: Vec<String> = entries().await.into_iter().map(|(_, key, _)| key).collect();
    assert_eq!(keys, vec!["public", "lazy"]);

    Pulse::record("type", "flushed", None).count();
    Pulse::flush();
    assert_eq!(Pulse::ingest().await, 0);
    let _ = app;
}

async fn user() -> User {
    create!(User {
        name: "Taylor",
        email: "taylor@laravel.com",
        password: "secret"
    })
    .await
    .expect("a user")
}

#[laravel::test(app = slow_app)]
async fn records_slow_requests_users_and_queries(app: Application) {
    let user = user().await;
    let login = app.get(format!("/login/{}", user.id)).await;
    login.assert_ok();
    app.get("/users").with_cookies_from(&login).await.assert_ok();

    let rows = entries().await;
    let slow_requests: Vec<&String> = rows
        .iter()
        .filter(|(kind, _, _)| kind == "slow_request")
        .map(|(_, key, _)| key)
        .collect();
    assert!(
        slow_requests
            .iter()
            .any(|key| key.starts_with(r#"["GET","\/users",""#) && key.ends_with(r#"users"]"#)),
        "the method, route and handler: {slow_requests:?}"
    );
    assert!(
        rows.iter()
            .any(|(kind, key, _)| kind == "user_request" && *key == user.id.to_string()),
        "the logged-in user's request"
    );
    assert!(
        rows.iter()
            .any(|(kind, key, _)| kind == "slow_user_request" && *key == user.id.to_string())
    );
    let queries: Vec<&String> = rows
        .iter()
        .filter(|(kind, _, _)| kind == "slow_query")
        .map(|(_, key, _)| key)
        .collect();
    assert!(queries.iter().any(|key| key.contains("users")), "{queries:?}");
    assert!(
        !queries.iter().any(|key| key.contains("pulse_")),
        "Pulse's own queries are ignored"
    );
    assert!(
        queries
            .iter()
            .any(|key| key.contains("users") && key.contains(r#"tests\/pulse.rs:"#)),
        "the call site: {queries:?}"
    );
}

#[laravel::test(app = app)]
async fn ignores_fast_requests(app: Application) {
    app.get("/users").await.assert_ok();
    let rows = entries().await;
    assert!(rows.iter().all(|(kind, _, _)| kind != "slow_request"));
    assert!(
        rows.iter().all(|(kind, _, _)| kind != "user_request"),
        "guests aren't users"
    );
}

#[laravel::test(app = app)]
async fn records_exceptions(app: Application) {
    app.get("/fail").await.assert_status(500);
    app.get("/fail").await.assert_status(500);

    let rows = Pulse::aggregate(
        "exception",
        &[Aggregate::Max, Aggregate::Count],
        Duration::from_secs(3600),
        None,
        "desc",
        101,
    )
    .await
    .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].count, Some(2.0));
    let key: Vec<Option<String>> = serde_json::from_str(rows[0].key.as_deref().unwrap()).unwrap();
    assert!(key[1].as_deref().unwrap().starts_with("tests/pulse.rs:"), "{key:?}");
}

#[laravel::test(app = app)]
async fn check_records_the_server(app: Application) {
    app.command("pulse:check --once").await.assert_successful();

    let values = Pulse::values("system", None).await.unwrap();
    let system: serde_json::Value = serde_json::from_str(&values["web-server-1"].value).unwrap();
    assert_eq!(system["name"], "Web Server 1");
    assert_eq!(system["cpu"], 42);
    assert_eq!(system["memory_total"], 8192);
    assert_eq!(system["memory_used"], 2048);
    assert_eq!(system["storage"][0]["directory"], "/");

    let rows = aggregates("where period = 60").await;
    let values: Vec<(&str, f64)> = rows.iter().map(|row| (row.r#type.as_str(), row.value)).collect();
    assert_eq!(values, vec![("cpu", 42.0), ("memory", 2048.0)]);

    // Throttled to every 15 seconds.
    app.command("pulse:check --once").await.assert_successful();
    let rows = aggregates("where period = 60").await;
    assert_eq!(rows.iter().map(|row| row.value).collect::<Vec<_>>(), vec![42.0, 2048.0]);
}

#[laravel::test(app = app)]
async fn clear_purges_data(app: Application) {
    Pulse::record("foo", "bar", None).count();
    Pulse::record("baz", "bar", None).count();
    Pulse::ingest().await;

    app.command("pulse:clear --type=foo").await.assert_successful();
    assert_eq!(entries().await.len(), 1);
    app.command("pulse:purge").await.assert_successful();
    assert!(entries().await.is_empty());
}

#[laravel::test(app = app)]
async fn the_dashboard_tags_carry_the_csp_nonce(app: Application) {
    let response = app
        .get("/pulse")
        .header("x-pulse", "1")
        .header("x-csp-nonce", "r4nd\"om<")
        .await;
    response.assert_ok();
    let html = response.text();
    let nonce = " nonce=\"r4nd&quot;om&lt;\">";
    assert_eq!(html.matches(&format!("<style{nonce}")).count(), 1);
    assert_eq!(html.matches(&format!("<script{nonce}")).count(), 2);
    assert!(!html.contains("<style>"));
    assert!(!html.contains("<script>"));
    assert!(html.contains(&format!(
        "<link href=\"https://fonts.bunny.net/css?family=figtree:300,400,500,600\" rel=\"stylesheet\"{} />",
        nonce.trim_end_matches('>')
    )));

    let response = app.get("/pulse").header("x-pulse", "1").await;
    response.assert_ok();
    let html = response.text();
    assert!(!html.contains("nonce"));
    assert_eq!(html.matches("<style>").count(), 1);
    assert_eq!(html.matches("<script>").count(), 2);
    assert!(
        html.contains(
            "<link href=\"https://fonts.bunny.net/css?family=figtree:300,400,500,600\" rel=\"stylesheet\" />"
        )
    );
}

#[laravel::test(app = app)]
async fn the_dashboard_has_no_inline_handlers_or_styles(app: Application) {
    let response = app.get("/pulse").header("x-pulse", "1").await;
    response.assert_ok();
    let html = response.text();
    assert!(!html.contains(" onchange="));
    assert!(!html.contains(" style="));
    // The cards' sort selects submit through the page's script.
    assert!(html.contains("<select name=\"slow-queries\" data-submit-on-change "));
    assert!(html.contains("event.target.matches('select[data-submit-on-change]')"));
    // The Queues legend's colors are classes in the page's stylesheet.
    assert!(html.contains("<div class=\"h-0.5 w-3 rounded-full pulse-queue-failed\"></div>Failed"));
    assert!(html.contains(".pulse-queue-failed{background:#e11d48}"));
    assert!(html.contains(".pulse-queue-queued{background:rgba(107,114,128,0.5)}"));
}

#[laravel::test(app = app)]
async fn each_application_keeps_its_own_gate(app: Application) {
    let other = configure_gated(&[], "x-other");
    other.get("/pulse").header("x-other", "1").await.assert_ok();
    other.get("/pulse").header("x-pulse", "1").await.assert_status(403);
    app.get("/pulse").header("x-pulse", "1").await.assert_ok();
    app.get("/pulse").header("x-other", "1").await.assert_status(403);
}

#[laravel::test(app = app)]
async fn the_dashboard_needs_the_view_pulse_gate(app: Application) {
    app.get("/pulse").await.assert_status(403);

    let user = user().await;
    at(&app, laravel::now().timestamp().as_second() - 60);
    Pulse::record("user_request", user.id.to_string(), None).count();
    Pulse::record("slow_request", r#"["GET","\/users","app::users"]"#, Some(1500))
        .max()
        .count();
    Pulse::record("exception", r#"["laravel::Error","src\/app.rs:12"]"#, Some(1))
        .max()
        .count();
    Pulse::ingest().await;
    app.travel_back();

    let response = app.get("/pulse").header("x-pulse", "1").await;
    response.assert_ok();
    let html = response.text();
    for card in [
        "Slow Requests",
        "Slow Queries",
        "Exceptions",
        "Slow Jobs",
        "Queues",
        "Cache",
        "Slow Outgoing Requests",
        "Top 10 Users Making Requests",
    ] {
        assert!(html.contains(card), "the {card} card");
    }
    assert!(html.contains("/users"));
    assert!(html.contains("app::users"));
    assert!(html.contains("1,500"));
    assert!(html.contains("laravel::Error"));
    assert!(html.contains("Taylor"), "the user's name from the model");
    assert!(html.contains("https://gravatar.com/avatar/"));

    let response = app
        .get("/pulse?period=7_days&slow-requests=count")
        .header("x-pulse", "1")
        .await;
    response.assert_ok();
    assert!(response.text().contains("past 7 days"));
}
