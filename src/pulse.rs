//! `Pulse`: the buffer that recorders fill, ingesting it, and reading the stored data.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use indexmap::IndexMap;
use laravel::lottery::Lottery;

use crate::config::{self, PulseConfig};
use crate::entry::{Aggregate, Entry, Item, PendingEntry, PendingValue, Value};
use crate::storage::{self, AggregateRow, AggregateTypesRow, Graph, StoredValue};

type Lazy = Box<dyn FnOnce() + Send>;
type Filter = Arc<dyn Fn(&Item) -> bool + Send + Sync>;
type ErrorHandler = Arc<dyn Fn(&laravel::Error) + Send + Sync>;
/// `Servers::detectCpuUsing()`: the CPU usage in percent.
pub type DetectCpu = Arc<dyn Fn() -> i64 + Send + Sync>;
/// `Servers::detectMemoryUsing()`: the total and used memory in megabytes.
pub type DetectMemory = Arc<dyn Fn() -> (i64, i64) + Send + Sync>;

/// One application's Pulse: its buffer and settings. PHP keeps one `Pulse` singleton per
/// process; Laravel Rust keeps one per application, in the application's configuration.
#[derive(Default)]
pub(crate) struct State {
    items: Mutex<Vec<Item>>,
    lazy: Mutex<Vec<Lazy>>,
    stopped: AtomicBool,
    evaluating_buffer: AtomicBool,
    filters: Mutex<Vec<Filter>>,
    handle_exceptions_using: Mutex<Option<ErrorHandler>>,
    pub(crate) detect_cpu: Mutex<Option<DetectCpu>>,
    pub(crate) detect_memory: Mutex<Option<DetectMemory>>,
    pub(crate) users: Mutex<Option<crate::users::ResolveUsers>>,
    pub(crate) resolve_id: Mutex<Option<crate::users::ResolveId>>,
}

impl State {
    /// `stopRecording()`, for a disabled Pulse.
    pub(crate) fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
    }
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("State").finish_non_exhaustive()
    }
}

/// Holds an application's [`State`] in its configuration, so recorders find it from anywhere in
/// the application.
#[derive(Debug, Clone, Default)]
pub(crate) struct Runtime(pub(crate) Arc<State>);

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The current application's state, or `None` outside an application or without the provider.
pub(crate) fn state() -> Option<Arc<State>> {
    laravel::context::Context::current()?;
    laravel::config().get::<Runtime>().map(|runtime| Arc::clone(&runtime.0))
}

tokio::task_local! {
    static IGNORING: ();
}

/// Whether the current task records nothing: inside [`Pulse::ignore`].
pub(crate) fn ignoring() -> bool {
    IGNORING.try_with(|()| ()).is_ok()
}

/// Whether Pulse records right now: recording isn't stopped or ignored.
pub(crate) fn recording(state: &State) -> bool {
    !state.stopped.load(Ordering::Relaxed) && !ignoring()
}

/// Buffers an item, as `record()` and `set()` do, and ingests early when the buffer is full.
pub(crate) fn push(item: Item) {
    let Some(state) = state() else { return };
    if !recording(&state) {
        return;
    }
    lock(&state.items).push(item);
    ingest_when_over_buffer_size(&state);
}

fn ingest_when_over_buffer_size(state: &Arc<State>) {
    // `record()` calls made while resolving lazy entries come back here, so skip them.
    if state.evaluating_buffer.swap(true, Ordering::AcqRel) {
        return;
    }
    let buffer = config::get::<PulseConfig>().ingest_buffer;
    if lock(&state.items).len() + lock(&state.lazy).len() > buffer {
        resolve_lazy(state);
    }
    if lock(&state.items).len() > buffer {
        // PHP ingests here, synchronously; ingesting is async in Rust, so it runs as
        // background work of the request or command.
        let _ = laravel::task::background(async {
            Pulse::ingest().await;
            Ok(())
        });
    }
    state.evaluating_buffer.store(false, Ordering::Release);
}

fn resolve_lazy(state: &State) {
    let lazy = std::mem::take(&mut *lock(&state.lazy));
    for resolve in lazy {
        rescue_panic(state, resolve);
    }
}

fn rescue_panic(state: &State, work: impl FnOnce()) {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).is_err() {
        handle(state, &laravel::Error::msg("A Pulse recorder panicked."));
    }
}

fn handle(state: &State, error: &laravel::Error) {
    let handler = lock(&state.handle_exceptions_using).clone();
    if let Some(handler) = handler {
        handler(error);
    }
}

/// `Pulse::rescue()`: hands an error to the handler from
/// [`Pulse::handle_exceptions_using`], and otherwise drops it, as PHP does.
pub(crate) fn rescue<T>(result: laravel::Result<T>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            if let Some(state) = state() {
                handle(&state, &error);
            }
            None
        }
    }
}

fn now() -> i64 {
    laravel::now().timestamp().as_second()
}

/// Pulse: the `Pulse` facade.
///
/// Recorders and your own code buffer entries with [`record`](Self::record) and values with
/// [`set`](Self::set). Pulse ingests the buffer at the end of each request, job and `pulse:check`
/// beat. The storage methods read what the dashboard shows.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pulse;

impl Pulse {
    /// Records an entry: `Pulse::record()`. Pick its aggregates on the returned entry, which is
    /// buffered at the end of the statement:
    ///
    /// ```ignore
    /// Pulse::record("user_sale", user.id.to_string(), Some(amount)).sum().count();
    /// ```
    pub fn record(r#type: impl Into<String>, key: impl Into<String>, value: Option<i64>) -> PendingEntry {
        let entry = state()
            .is_some_and(|state| recording(&state))
            .then(|| Entry::new(now(), r#type, key, value));
        PendingEntry { entry }
    }

    /// Sets a value, keeping only the latest per type and key: `Pulse::set()`.
    pub fn set(r#type: impl Into<String>, key: impl Into<String>, value: impl Into<String>) -> PendingValue {
        let value = state()
            .is_some_and(|state| recording(&state))
            .then(|| Value::new(now(), r#type, key, value));
        PendingValue { value }
    }

    /// Records entries lazily, when the buffer is ingested: `Pulse::lazy()`.
    pub fn lazy(record: impl FnOnce() + Send + 'static) {
        let Some(state) = state() else { return };
        if recording(&state) {
            lock(&state.lazy).push(Box::new(record));
            ingest_when_over_buffer_size(&state);
        }
    }

    /// Reports an error to Pulse's exceptions recorder: `Pulse::report()`.
    pub fn report(error: &laravel::Error) {
        crate::recorders::exceptions::record(error);
    }

    /// Starts recording: `Pulse::startRecording()`.
    pub fn start_recording() {
        if let Some(state) = state() {
            state.stopped.store(false, Ordering::Relaxed);
        }
    }

    /// Stops recording: `Pulse::stopRecording()`.
    pub fn stop_recording() {
        if let Some(state) = state() {
            state.stopped.store(true, Ordering::Relaxed);
        }
    }

    /// Runs `work` without recording anything it does: `Pulse::ignore()`.
    pub async fn ignore<F: Future>(work: F) -> F::Output {
        IGNORING.scope((), work).await
    }

    /// Empties the buffer: `Pulse::flush()`.
    pub fn flush() {
        if let Some(state) = state() {
            lock(&state.items).clear();
            lock(&state.lazy).clear();
        }
    }

    /// Keeps only the items `filter` accepts: `Pulse::filter()`.
    pub fn filter(filter: impl Fn(&Item) -> bool + Send + Sync + 'static) {
        if let Some(state) = state() {
            lock(&state.filters).push(Arc::new(filter));
        }
    }

    /// Handles the errors Pulse runs into while recording and ingesting, which it otherwise
    /// drops: `Pulse::handleExceptionsUsing()`.
    pub fn handle_exceptions_using(handler: impl Fn(&laravel::Error) + Send + Sync + 'static) {
        if let Some(state) = state() {
            *lock(&state.handle_exceptions_using) = Some(Arc::new(handler));
        }
    }

    /// Whether the buffer holds anything: `Pulse::wantsIngesting()`.
    #[must_use]
    pub fn wants_ingesting() -> bool {
        state().is_some_and(|state| !lock(&state.items).is_empty() || !lock(&state.lazy).is_empty())
    }

    /// Hands the buffer to the ingest driver and returns how many items it took:
    /// `Pulse::ingest()`. Now and then, by the `ingest.trim.lottery` odds, trims the ingest too.
    pub async fn ingest() -> usize {
        let Some(state) = state() else { return 0 };
        resolve_lazy(&state);
        Self::ignore(async {
            let items = std::mem::take(&mut *lock(&state.items));
            let filters = lock(&state.filters).clone();
            let items: Vec<Item> = items
                .into_iter()
                .filter(|item| filters.iter().all(|filter| filter(item)))
                .collect();
            if items.is_empty() {
                return 0;
            }
            let count = items.len();
            let count = rescue(crate::ingest::ingest(items).await).map_or(0, |()| count);
            let (wins, out_of) = config::get::<PulseConfig>().ingest_trim_lottery;
            if Lottery::odds(wins, out_of).draw() {
                rescue(crate::ingest::trim().await);
            }
            count
        })
        .await
    }

    /// Moves the ingested items to storage, for ingest drivers that queue them, and returns how
    /// many it moved: `Pulse::digest()`.
    pub async fn digest() -> usize {
        Self::ignore(async { rescue(crate::ingest::digest().await).unwrap_or(0) }).await
    }

    /// Deletes stored data older than `storage.trim.keep`: `Pulse::trim()`.
    ///
    /// # Errors
    ///
    /// Fails when the database does.
    pub async fn trim() -> laravel::Result<()> {
        Self::ignore(storage::trim()).await
    }

    /// Deletes all stored data, or only that of `types`: `Pulse::purge()`.
    ///
    /// # Errors
    ///
    /// Fails when the database does.
    pub async fn purge(types: Option<&[String]>) -> laravel::Result<()> {
        Self::ignore(storage::purge(types)).await
    }

    /// The values of a type, by key: `Pulse::values()`.
    ///
    /// # Errors
    ///
    /// Fails when the database does.
    pub async fn values(r#type: &str, keys: Option<&[String]>) -> laravel::Result<IndexMap<String, StoredValue>> {
        Self::ignore(storage::values(r#type, keys)).await
    }

    /// The aggregates of `types` for a graph of 60 points over `interval`: `Pulse::graph()`.
    ///
    /// # Errors
    ///
    /// Fails when the database does.
    pub async fn graph(types: &[&str], aggregate: Aggregate, interval: Duration) -> laravel::Result<Graph> {
        Self::ignore(storage::graph(types, aggregate, interval)).await
    }

    /// The aggregates of a type over `interval`, by key: `Pulse::aggregate()`. `order_by` is one of
    /// `aggregates`, the first by default, and `direction` is `asc` or `desc`.
    ///
    /// # Errors
    ///
    /// Fails when the database does, or `direction` isn't `asc` or `desc`.
    pub async fn aggregate(
        r#type: &str,
        aggregates: &[Aggregate],
        interval: Duration,
        order_by: Option<Aggregate>,
        direction: &str,
        limit: usize,
    ) -> laravel::Result<Vec<AggregateRow>> {
        Self::ignore(storage::aggregate(
            r#type, aggregates, interval, order_by, direction, limit,
        ))
        .await
    }

    /// One aggregate of several types over `interval`, by key: `Pulse::aggregateTypes()`.
    ///
    /// # Errors
    ///
    /// Fails when the database does, or `direction` isn't `asc` or `desc`.
    pub async fn aggregate_types(
        types: &[&str],
        aggregate: Aggregate,
        interval: Duration,
        order_by: Option<&str>,
        direction: &str,
        limit: usize,
    ) -> laravel::Result<Vec<AggregateTypesRow>> {
        Self::ignore(storage::aggregate_types(
            types, aggregate, interval, order_by, direction, limit,
        ))
        .await
    }

    /// One aggregate of each of `types` over `interval`: `Pulse::aggregateTotal()` with a list.
    ///
    /// # Errors
    ///
    /// Fails when the database does.
    pub async fn aggregate_totals(
        types: &[&str],
        aggregate: Aggregate,
        interval: Duration,
    ) -> laravel::Result<IndexMap<String, f64>> {
        Self::ignore(storage::aggregate_total(types, aggregate, interval)).await
    }

    /// One aggregate of a type over `interval`: `Pulse::aggregateTotal()` with one type.
    ///
    /// # Errors
    ///
    /// Fails when the database does.
    pub async fn aggregate_total(r#type: &str, aggregate: Aggregate, interval: Duration) -> laravel::Result<f64> {
        let totals = Self::aggregate_totals(&[r#type], aggregate, interval).await?;
        Ok(totals.values().next().copied().unwrap_or(0.0))
    }
}
