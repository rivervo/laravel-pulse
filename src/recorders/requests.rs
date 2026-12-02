//! `Recorders\SlowRequests` and `Recorders\UserRequests`, as middleware, and ingesting at the end
//! of each request.

use laravel::http::{Middleware, Next, Request, Response};
use serde::{Deserialize, Serialize};

use super::{php_json, should_ignore, should_sample, threshold};
use crate::Pulse;
use crate::config::{self, SlowRequestsConfig, UserRequestsConfig};

const ROUTE_KEY: &str = "laravel_pulse.route";

/// What the route middleware learns about a request.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct MatchedRoute {
    method: String,
    path: String,
    via: String,
    user_id: Option<String>,
}

/// Remembers the matched route and the logged-in user's ID for [`RecordRequests`]. Added to the
/// `web` and `api` groups, so it runs after the route matched and the session started.
#[derive(Debug, Clone, Copy, Default)]
pub struct RememberRoute;

impl Middleware for RememberRoute {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let Some(route) = request.current_route() else {
            return Ok(next.run(request).await);
        };
        // `resolveRoutePath()`: the domain and the route's URI, and the handler as the action.
        let path = format!(
            "{}/{}",
            route.domain().unwrap_or_default(),
            route.uri().trim_start_matches('/')
        );
        let via = route.handler().to_owned();
        let method = request.method().to_string();
        let resolve = crate::pulse::state().and_then(|state| {
            *state
                .resolve_id
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        });
        let (request, user_id) = match resolve {
            Some(resolve) => {
                let (parts, body) = request.into_http().into_parts();
                let user_id = resolve(&parts).await;
                (Request::from_http(http::Request::from_parts(parts, body)), user_id)
            }
            None => (request, None),
        };
        laravel::context::add_hidden(
            ROUTE_KEY,
            MatchedRoute {
                method,
                path,
                via,
                user_id,
            },
        );
        Ok(next.run(request).await)
    }
}

/// Records each request's duration and user, then ingests Pulse's buffer: the `SlowRequests` and
/// `UserRequests` recorders and `whenRequestLifecycleIsLongerThan(-1, ingest)`. Added as global
/// middleware, so the duration covers the whole request.
#[derive(Debug, Clone, Copy, Default)]
pub struct RecordRequests;

impl Middleware for RecordRequests {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let started_at = super::now();
        let started = std::time::Instant::now();
        let response = next.run(request).await;
        #[allow(clippy::cast_possible_truncation)]
        let duration = started.elapsed().as_millis() as i64;

        if let Some(route) = laravel::context::get_hidden::<MatchedRoute>(ROUTE_KEY) {
            record_slow_request(&route, started_at, duration);
            record_user_request(&route, started_at);
        }
        Pulse::ingest().await;
        Ok(response)
    }
}

/// `SlowRequests::record()`.
fn record_slow_request(route: &MatchedRoute, started_at: i64, duration: i64) {
    let config = config::get::<SlowRequestsConfig>();
    if !config.enabled || !should_sample(config.sample_rate) {
        return;
    }
    let limit = i64::try_from(threshold(config.threshold, &config.thresholds, &route.path)).unwrap_or(i64::MAX);
    if should_ignore(&config.ignore, &route.path) || duration < limit {
        return;
    }
    Pulse::record(
        "slow_request",
        php_json(&[Some(&route.method), Some(&route.path), Some(&route.via)]),
        Some(duration),
    )
    .at(started_at)
    .max()
    .count();
    if let Some(user_id) = &route.user_id {
        Pulse::record("slow_user_request", user_id.clone(), None)
            .at(started_at)
            .count();
    }
}

/// `UserRequests::record()`.
fn record_user_request(route: &MatchedRoute, started_at: i64) {
    let config = config::get::<UserRequestsConfig>();
    let Some(user_id) = &route.user_id else { return };
    if !config.enabled || !should_sample(config.sample_rate) || should_ignore(&config.ignore, &route.path) {
        return;
    }
    Pulse::record("user_request", user_id.clone(), None)
        .at(started_at)
        .count();
}
