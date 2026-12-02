//! The package's settings: `config/pulse.php`, with the same environment variables and defaults.
//! The general settings are in [`PulseConfig`], and each recorder's are in a section of its own,
//! as the `recorders` array holds them in PHP.

use laravel::config::Section;

/// `config/pulse.php` without its `recorders`.
#[derive(Debug, Clone, Section)]
pub struct PulseConfig {
    /// The dashboard's path: `path`, `PULSE_PATH`.
    #[env("PULSE_PATH", default = "pulse")]
    pub path: String,

    /// The master switch for every recorder: `enabled`, `PULSE_ENABLED`.
    #[env("PULSE_ENABLED", default = true)]
    pub enabled: bool,

    /// `storage.driver`, `PULSE_STORAGE_DRIVER`. Only `database` exists, as in PHP.
    #[env("PULSE_STORAGE_DRIVER", default = "database")]
    pub storage_driver: String,

    /// How long stored data is kept: `storage.trim.keep`, `PULSE_STORAGE_KEEP`. At most 7 days.
    #[env("PULSE_STORAGE_KEEP", default = "7 days")]
    pub storage_keep: String,

    /// The database connection: `storage.database.connection`, `PULSE_DB_CONNECTION`. `None` uses
    /// the default connection.
    #[env("PULSE_DB_CONNECTION")]
    pub storage_connection: Option<String>,

    /// Rows written per statement: `storage.database.chunk`.
    #[section(default = 1000)]
    pub storage_chunk: usize,

    /// `ingest.driver`, `PULSE_INGEST_DRIVER`: `storage`, `redis` or `null`.
    #[env("PULSE_INGEST_DRIVER", default = "storage")]
    pub ingest_driver: String,

    /// Items buffered in memory before they're ingested early: `ingest.buffer`,
    /// `PULSE_INGEST_BUFFER`.
    #[env("PULSE_INGEST_BUFFER", default = 5000)]
    pub ingest_buffer: usize,

    /// The odds of trimming after an ingest: `ingest.trim.lottery`, `[1, 1000]`.
    #[section(default = (1, 1000))]
    pub ingest_trim_lottery: (u32, u32),

    /// How long the Redis stream keeps items: `ingest.trim.keep`, `PULSE_INGEST_KEEP`. A whole
    /// number keeps that many items instead.
    #[env("PULSE_INGEST_KEEP", default = "7 days")]
    pub ingest_keep: String,

    /// The Redis connection of the `redis` ingest: `ingest.redis.connection`,
    /// `PULSE_REDIS_CONNECTION`.
    #[env("PULSE_REDIS_CONNECTION")]
    pub redis_connection: Option<String>,

    /// Stream items read at once by `pulse:work`: `ingest.redis.chunk`.
    #[section(default = 1000)]
    pub redis_chunk: usize,

    /// The cache store for locks, throttling and the restart signal: `cache`,
    /// `PULSE_CACHE_DRIVER`. `None` uses the default store.
    #[env("PULSE_CACHE_DRIVER")]
    pub cache: Option<String>,
}

/// `Recorders\CacheInteractions`. Laravel Rust's cache dispatches no events yet, so the recorder
/// can't record; the settings are here so the dashboard's card reads them as in PHP.
#[derive(Debug, Clone, Section)]
pub struct CacheInteractionsConfig {
    /// `PULSE_CACHE_INTERACTIONS_ENABLED`.
    #[env("PULSE_CACHE_INTERACTIONS_ENABLED", default = true)]
    pub enabled: bool,
    /// `PULSE_CACHE_INTERACTIONS_SAMPLE_RATE`.
    #[env("PULSE_CACHE_INTERACTIONS_SAMPLE_RATE", default = 1.0)]
    pub sample_rate: f64,
}

/// `Recorders\Exceptions`.
#[derive(Debug, Clone, Section)]
pub struct ExceptionsConfig {
    /// `PULSE_EXCEPTIONS_ENABLED`.
    #[env("PULSE_EXCEPTIONS_ENABLED", default = true)]
    pub enabled: bool,
    /// `PULSE_EXCEPTIONS_SAMPLE_RATE`.
    #[env("PULSE_EXCEPTIONS_SAMPLE_RATE", default = 1.0)]
    pub sample_rate: f64,
    /// Whether to record where the error happened: `PULSE_EXCEPTIONS_LOCATION`.
    #[env("PULSE_EXCEPTIONS_LOCATION", default = true)]
    pub location: bool,
    /// Error types to ignore, as PHP regular expressions such as `/^MyError/`.
    #[section(default = Vec::new())]
    pub ignore: Vec<String>,
}

/// `Recorders\Queues`.
#[derive(Debug, Clone, Section)]
pub struct QueuesConfig {
    /// `PULSE_QUEUES_ENABLED`.
    #[env("PULSE_QUEUES_ENABLED", default = true)]
    pub enabled: bool,
    /// `PULSE_QUEUES_SAMPLE_RATE`.
    #[env("PULSE_QUEUES_SAMPLE_RATE", default = 1.0)]
    pub sample_rate: f64,
    /// Job names to ignore, as PHP regular expressions.
    #[section(default = Vec::new())]
    pub ignore: Vec<String>,
}

/// `Recorders\Servers`.
#[derive(Debug, Clone, Section)]
pub struct ServersConfig {
    /// The server's name: `PULSE_SERVER_NAME`, the host name by default.
    #[env("PULSE_SERVER_NAME")]
    pub server_name: Option<String>,
    /// Directories whose disks are reported: `PULSE_SERVER_DIRECTORIES`, separated by `:`.
    #[env("PULSE_SERVER_DIRECTORIES", separator = ":", default = vec!["/".to_owned()])]
    pub directories: Vec<String>,
}

/// `Recorders\SlowJobs`.
#[derive(Debug, Clone, Section)]
pub struct SlowJobsConfig {
    /// `PULSE_SLOW_JOBS_ENABLED`.
    #[env("PULSE_SLOW_JOBS_ENABLED", default = true)]
    pub enabled: bool,
    /// `PULSE_SLOW_JOBS_SAMPLE_RATE`.
    #[env("PULSE_SLOW_JOBS_SAMPLE_RATE", default = 1.0)]
    pub sample_rate: f64,
    /// Milliseconds: `PULSE_SLOW_JOBS_THRESHOLD`.
    #[env("PULSE_SLOW_JOBS_THRESHOLD", default = 1000)]
    pub threshold: u64,
    /// Thresholds by pattern, checked before `threshold`: PHP's `threshold` array.
    #[section(default = Vec::new())]
    pub thresholds: Vec<(String, u64)>,
    /// Job names to ignore, as PHP regular expressions.
    #[section(default = Vec::new())]
    pub ignore: Vec<String>,
}

/// `Recorders\SlowOutgoingRequests`. Laravel Rust's HTTP client dispatches no events yet, so the
/// recorder can't record; the settings are here so the dashboard's card reads them as in PHP.
#[derive(Debug, Clone, Section)]
pub struct SlowOutgoingRequestsConfig {
    /// `PULSE_SLOW_OUTGOING_REQUESTS_ENABLED`.
    #[env("PULSE_SLOW_OUTGOING_REQUESTS_ENABLED", default = true)]
    pub enabled: bool,
    /// `PULSE_SLOW_OUTGOING_REQUESTS_SAMPLE_RATE`.
    #[env("PULSE_SLOW_OUTGOING_REQUESTS_SAMPLE_RATE", default = 1.0)]
    pub sample_rate: f64,
    /// Milliseconds: `PULSE_SLOW_OUTGOING_REQUESTS_THRESHOLD`.
    #[env("PULSE_SLOW_OUTGOING_REQUESTS_THRESHOLD", default = 1000)]
    pub threshold: u64,
}

/// `Recorders\SlowQueries`.
#[derive(Debug, Clone, Section)]
pub struct SlowQueriesConfig {
    /// `PULSE_SLOW_QUERIES_ENABLED`.
    #[env("PULSE_SLOW_QUERIES_ENABLED", default = true)]
    pub enabled: bool,
    /// `PULSE_SLOW_QUERIES_SAMPLE_RATE`.
    #[env("PULSE_SLOW_QUERIES_SAMPLE_RATE", default = 1.0)]
    pub sample_rate: f64,
    /// Milliseconds: `PULSE_SLOW_QUERIES_THRESHOLD`.
    #[env("PULSE_SLOW_QUERIES_THRESHOLD", default = 1000)]
    pub threshold: u64,
    /// Thresholds by pattern, checked before `threshold`.
    #[section(default = Vec::new())]
    pub thresholds: Vec<(String, u64)>,
    /// Whether to record the query's call site: `PULSE_SLOW_QUERIES_LOCATION`.
    #[env("PULSE_SLOW_QUERIES_LOCATION", default = true)]
    pub location: bool,
    /// Longer SQL is cut to this many characters: `PULSE_SLOW_QUERIES_MAX_QUERY_LENGTH`.
    #[env("PULSE_SLOW_QUERIES_MAX_QUERY_LENGTH")]
    pub max_query_length: Option<usize>,
    /// SQL to ignore, as PHP regular expressions. Pulse's and Telescope's tables by default.
    #[section(default = vec![r#"/(["`])pulse_[\w]+?\1/"#.to_owned(), r#"/(["`])telescope_[\w]+?\1/"#.to_owned()])]
    pub ignore: Vec<String>,
}

/// `Recorders\SlowRequests`.
#[derive(Debug, Clone, Section)]
pub struct SlowRequestsConfig {
    /// `PULSE_SLOW_REQUESTS_ENABLED`.
    #[env("PULSE_SLOW_REQUESTS_ENABLED", default = true)]
    pub enabled: bool,
    /// `PULSE_SLOW_REQUESTS_SAMPLE_RATE`.
    #[env("PULSE_SLOW_REQUESTS_SAMPLE_RATE", default = 1.0)]
    pub sample_rate: f64,
    /// Milliseconds: `PULSE_SLOW_REQUESTS_THRESHOLD`.
    #[env("PULSE_SLOW_REQUESTS_THRESHOLD", default = 1000)]
    pub threshold: u64,
    /// Thresholds by pattern, checked before `threshold`.
    #[section(default = Vec::new())]
    pub thresholds: Vec<(String, u64)>,
    /// Paths to ignore, as PHP regular expressions. The dashboard and Telescope's by default
    /// (`#^/pulse$#` and `#^/telescope#`); the dashboard's follows `PULSE_PATH`.
    #[section(default = Vec::new())]
    pub ignore: Vec<String>,
}

/// `Recorders\UserJobs`. Laravel Rust's queue dispatches no event when a job is queued yet, so
/// the recorder can't record; the settings are here so the dashboard's card reads them as in PHP.
#[derive(Debug, Clone, Section)]
pub struct UserJobsConfig {
    /// `PULSE_USER_JOBS_ENABLED`.
    #[env("PULSE_USER_JOBS_ENABLED", default = true)]
    pub enabled: bool,
    /// `PULSE_USER_JOBS_SAMPLE_RATE`.
    #[env("PULSE_USER_JOBS_SAMPLE_RATE", default = 1.0)]
    pub sample_rate: f64,
}

/// `Recorders\UserRequests`.
#[derive(Debug, Clone, Section)]
pub struct UserRequestsConfig {
    /// `PULSE_USER_REQUESTS_ENABLED`.
    #[env("PULSE_USER_REQUESTS_ENABLED", default = true)]
    pub enabled: bool,
    /// `PULSE_USER_REQUESTS_SAMPLE_RATE`.
    #[env("PULSE_USER_REQUESTS_SAMPLE_RATE", default = 1.0)]
    pub sample_rate: f64,
    /// Paths to ignore, as PHP regular expressions. The dashboard and Telescope's by default
    /// (`#^/pulse$#` and `#^/telescope#`); the dashboard's follows `PULSE_PATH`.
    #[section(default = Vec::new())]
    pub ignore: Vec<String>,
}

/// The default ignored paths of the request recorders: `#^/pulse$#` and `#^/telescope#`.
pub(crate) fn default_request_ignores(path: &str) -> Vec<String> {
    vec![format!("#^/{}$#", path.trim_matches('/')), "#^/telescope#".to_owned()]
}

/// The application's section `T`, or its defaults outside an application.
pub(crate) fn get<T: Clone + Default + Send + Sync + 'static>() -> T {
    if laravel::context::Context::current().is_none() {
        return T::default();
    }
    laravel::config().get::<T>().cloned().unwrap_or_default()
}
