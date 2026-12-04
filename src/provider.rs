//! The service provider: `PulseServiceProvider`.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, PoisonError};

use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::event::Event;
use laravel::foundation::ServiceProvider;
use laravel::queue::events::JobProcessed;

use crate::config::{
    ExceptionsConfig, PulseConfig, QueuesConfig, SlowJobsConfig, SlowQueriesConfig, SlowRequestsConfig,
    UserRequestsConfig, default_request_ignores,
};
use crate::events::SharedBeat;
use crate::pulse::{DetectCpu, DetectMemory, Runtime, State};
use crate::recorders::requests::{RecordRequests, RememberRoute};
use crate::users::ResolveUsers;

/// Registers Pulse's configuration, migration, recorders, dashboard and `pulse:*` commands:
///
/// ```ignore
/// Application::configure()
///     .with_providers(|providers| {
///         providers.add(
///             PulseServiceProvider::new()
///                 .user::<User>()
///                 .gate(|request| Box::pin(async move { request.headers.contains_key("x-admin") })),
///         );
///     })
/// ```
#[derive(Clone, Default)]
pub struct PulseServiceProvider {
    gate: Option<crate::http::Gate>,
    users: Option<ResolveUsers>,
    resolve_id: Option<crate::users::ResolveId>,
    detect_cpu: Option<DetectCpu>,
    detect_memory: Option<DetectMemory>,
    ignore_routes: bool,
}

impl PulseServiceProvider {
    /// Creates the provider.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Defines the `viewPulse` gate: who may open the dashboard. Without it, only the `local`
    /// environment may, as PHP's default `Gate::define('viewPulse', ...)`.
    #[must_use]
    pub fn gate(
        mut self,
        gate: impl Fn(&http::request::Parts) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> + Send + Sync + 'static,
    ) -> Self {
        self.gate = Some(Arc::new(gate));
        self
    }

    /// Records the logged-in `U` of each request for the `UserRequests` and `SlowRequests`
    /// recorders, and shows users on the dashboard from the `U` model, by ID: its `name`, `email`
    /// and `avatar` fields, as PHP's `Users` resolver reads them from the user provider's model.
    #[must_use]
    pub fn user<U>(mut self) -> Self
    where
        U: laravel::auth::Authenticatable + laravel::model::Model + serde::Serialize + Send + Sync + 'static,
        U::Key: serde::de::DeserializeOwned + laravel::db::IntoExpr + Send,
    {
        self.resolve_id = Some(crate::users::resolve_id::<U>);
        self.users = Some(crate::users::model_resolver::<U>());
        self
    }

    /// Loads users for the dashboard yourself: `Pulse::users()`. Return each user's fields by
    /// ID; `name`, `email` (shown as the extra line) and `avatar` are read.
    #[must_use]
    pub fn users<F, Fut>(mut self, resolve: F) -> Self
    where
        F: Fn(Vec<String>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = indexmap::IndexMap<String, serde_json::Value>> + Send + 'static,
    {
        self.users = Some(Arc::new(move |keys| Box::pin(resolve(keys))));
        self
    }

    /// Measures the CPU usage yourself: `Servers::detectCpuUsing()`.
    #[must_use]
    pub fn detect_cpu_using(mut self, detect: impl Fn() -> i64 + Send + Sync + 'static) -> Self {
        self.detect_cpu = Some(Arc::new(detect));
        self
    }

    /// Measures the total and used memory in megabytes yourself: `Servers::detectMemoryUsing()`.
    #[must_use]
    pub fn detect_memory_using(mut self, detect: impl Fn() -> (i64, i64) + Send + Sync + 'static) -> Self {
        self.detect_memory = Some(Arc::new(detect));
        self
    }

    /// Doesn't register the dashboard's route: `Pulse::ignoreRoutes()`.
    #[must_use]
    pub const fn ignore_routes(mut self) -> Self {
        self.ignore_routes = true;
        self
    }
}

laravel::db::migrations!(fn migrations = "database/migrations");

impl ServiceProvider for PulseServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
        let path = config.section::<PulseConfig>().path.clone();
        let slow_requests = config.section_mut::<SlowRequestsConfig>();
        if slow_requests.ignore.is_empty() {
            slow_requests.ignore = default_request_ignores(&path);
        }
        let user_requests = config.section_mut::<UserRequestsConfig>();
        if user_requests.ignore.is_empty() {
            user_requests.ignore = default_request_ignores(&path);
        }
        let state = State::default();
        *state.detect_cpu.lock().unwrap_or_else(PoisonError::into_inner) = self.detect_cpu.clone();
        *state.detect_memory.lock().unwrap_or_else(PoisonError::into_inner) = self.detect_memory.clone();
        *state.users.lock().unwrap_or_else(PoisonError::into_inner) = self.users.clone();
        *state.resolve_id.lock().unwrap_or_else(PoisonError::into_inner) = self.resolve_id;
        config.set(Runtime(Arc::new(state)));
    }

    fn register(&self, app: &mut Registrar) {
        app.migrations().add(migrations());
        app.discover(env!("CARGO_CRATE_NAME"));
        if let Some(gate) = &self.gate {
            app.instance(crate::http::ViewPulse(gate.clone()));
        }
        let config = app.config().section::<PulseConfig>().clone();

        if config.enabled {
            app.middleware().append(RecordRequests);
            app.middleware().web(|web| {
                web.append(RememberRoute);
            });
            app.middleware().api(|api| {
                api.append(RememberRoute);
            });
            if app.config().section::<ExceptionsConfig>().enabled {
                app.errors().report_all(crate::recorders::exceptions::record);
            }
            app.events()
                .listen(async |event: Event<SharedBeat>| crate::recorders::servers::record(event).await);
            let jobs =
                app.config().section::<SlowJobsConfig>().enabled || app.config().section::<QueuesConfig>().enabled;
            if jobs {
                app.events()
                    .listen(async |event: Event<JobProcessed>| crate::recorders::jobs::on_job_processed(event).await);
            }
        }

        if !self.ignore_routes {
            let path = config.path.clone();
            app.routing().web(move |route| crate::http::routes(route, &path));
        }
    }

    async fn boot(&self, app: &laravel::container::Container) -> laravel::Result<()> {
        let config = app.config();
        if !config.section::<PulseConfig>().enabled {
            if let Some(runtime) = config.get::<Runtime>() {
                runtime.0.stop();
            }
            return Ok(());
        }
        if config.section::<SlowQueriesConfig>().enabled {
            app.resolve::<laravel::db::DatabaseManager>()
                .await?
                .listen(crate::recorders::queries::record);
        }
        Ok(())
    }
}
