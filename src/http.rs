//! The dashboard's route and the `Authorize` middleware with the `viewPulse` gate.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use laravel::http::{Middleware, Next, Request, Response};
use laravel::routing::Router;

use crate::dashboard::{self, Query};

/// Decides who may open the dashboard: the `viewPulse` gate.
pub type Gate = Arc<dyn Fn(&http::request::Parts) -> Pin<Box<dyn Future<Output = bool> + Send + '_>> + Send + Sync>;

/// The application's `viewPulse` gate, kept in its container so each application has its own.
#[derive(Clone)]
pub(crate) struct ViewPulse(pub(crate) Gate);

/// The `viewPulse` gate: the gate given to
/// [`PulseServiceProvider::gate`](crate::PulseServiceProvider::gate), or only in the `local`
/// environment, as PHP's default definition.
pub async fn view_pulse(request: &http::request::Parts) -> bool {
    match laravel::resolve::<ViewPulse>().await {
        Ok(gate) => (gate.0)(request).await,
        Err(_) => laravel::config().app.env.is_local(),
    }
}

/// `Http\Middleware\Authorize`: a `403` unless the `viewPulse` gate allows the request.
#[derive(Debug, Clone, Copy, Default)]
pub struct Authorize;

impl Middleware for Authorize {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let (parts, body) = request.into_http().into_parts();
        if !view_pulse(&parts).await {
            return Err(laravel::abort(403));
        }
        Ok(next
            .run(Request::from_http(http::Request::from_parts(parts, body)))
            .await)
    }
}

/// `GET /pulse`: the dashboard.
pub async fn dashboard(request: Request) -> laravel::Result<Response> {
    let query = Query::parse(request.uri().query());
    let html = crate::Pulse::ignore(dashboard::render(&query)).await?;
    let mut response = Response::new(html);
    response.headers_mut().insert(
        http::header::CONTENT_TYPE,
        http::HeaderValue::from_static("text/html; charset=UTF-8"),
    );
    Ok(response)
}

pub(crate) fn routes(router: &mut Router, path: &str) {
    let path = format!("/{}", path.trim_matches('/'));
    router.middleware(Authorize).group(|route| {
        route.get(&path, dashboard);
    });
}
