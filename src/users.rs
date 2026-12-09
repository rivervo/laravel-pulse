//! `Users`: the name, extra line and avatar shown for a user ID on the dashboard.

use std::fmt::Write as _;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, PoisonError};

use indexmap::IndexMap;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

/// How the dashboard shows a user: `Users::find()`'s object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UserCard {
    /// The name.
    pub name: String,
    /// The line under the name, the email by default.
    pub extra: String,
    /// The avatar's URL.
    pub avatar: String,
}

impl UserCard {
    /// The card of a user's model fields, as `Users::find()` builds it: `name`, `email` and
    /// `avatar`, with a Gravatar when there's no avatar.
    #[must_use]
    pub fn from_fields(key: &str, fields: Option<&Value>) -> Self {
        let field = |name: &str| {
            fields
                .and_then(|fields| fields.get(name))
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        let email = field("email");
        Self {
            name: field("name").unwrap_or_else(|| format!("ID: {key}")),
            extra: email.clone().unwrap_or_default(),
            avatar: field("avatar").unwrap_or_else(|| match &email {
                Some(email) => format!(
                    "https://gravatar.com/avatar/{}?d=mp",
                    Sha256::digest(email.trim().to_lowercase().as_bytes()).iter().fold(
                        String::new(),
                        |mut hex, byte| {
                            let _ = write!(hex, "{byte:02x}");
                            hex
                        }
                    )
                ),
                None => "https://gravatar.com/avatar?d=mp".to_owned(),
            }),
        }
    }
}

/// Loads the users of some IDs, as JSON objects by ID.
pub(crate) type ResolveUsers =
    Arc<dyn Fn(Vec<String>) -> Pin<Box<dyn Future<Output = IndexMap<String, Value>> + Send>> + Send + Sync>;

/// `Users::load()` and `find()`: the card of each ID, by the provider's resolver.
pub(crate) async fn load(keys: &[String]) -> IndexMap<String, UserCard> {
    let resolver =
        crate::pulse::state().and_then(|state| state.users.lock().unwrap_or_else(PoisonError::into_inner).clone());
    let users = match resolver {
        Some(resolve) => resolve(keys.to_vec()).await,
        None => IndexMap::new(),
    };
    keys.iter()
        .map(|key| (key.clone(), UserCard::from_fields(key, users.get(key))))
        .collect()
}

/// The loader of `U`'s models by ID, for `PulseServiceProvider::user::<U>()`.
pub(crate) fn model_resolver<U>() -> ResolveUsers
where
    U: laravel::model::Model + Serialize + Send + Sync + 'static,
    U::Key: serde::de::DeserializeOwned + laravel::db::IntoExpr + Send,
{
    Arc::new(|keys: Vec<String>| {
        Box::pin(async move {
            let parsed: Vec<U::Key> = keys
                .iter()
                .filter_map(|key| {
                    serde_json::from_str::<U::Key>(key)
                        .ok()
                        .or_else(|| serde_json::from_value(Value::String(key.clone())).ok())
                })
                .collect();
            if parsed.is_empty() {
                return IndexMap::new();
            }
            let Ok(models) = laravel::model::__query::<U>().find_many(parsed).await else {
                return IndexMap::new();
            };
            models
                .iter()
                .filter_map(|model| {
                    let key = U::META.key.get(model).to_string();
                    Some((key, serde_json::to_value(model).ok()?))
                })
                .collect()
        })
    })
}

/// Resolves the logged-in user's ID of a request.
pub(crate) type ResolveId =
    for<'a> fn(&'a http::request::Parts) -> Pin<Box<dyn Future<Output = Option<String>> + Send + 'a>>;

/// The request's `Auth` for `U`. laravel-rust 0.3 made `Auth::of` crate-private, so this goes
/// through its public extractor on a copy of the request's head (the extensions share the
/// request's auth cache, so the user is loaded once).
async fn auth_of<U: laravel::auth::Authenticatable>(parts: &http::request::Parts) -> Option<laravel::auth::Auth<U>> {
    use axum::extract::FromRequestParts;

    let (mut head, ()) = http::Request::new(()).into_parts();
    head.method = parts.method.clone();
    head.uri = parts.uri.clone();
    head.version = parts.version;
    head.headers = parts.headers.clone();
    head.extensions = parts.extensions.clone();
    laravel::auth::Auth::<U>::from_request_parts(&mut head, &()).await.ok()
}

/// The request's logged-in `U`'s ID: `ResolvesUsers::key()`.
pub(crate) fn resolve_id<U>(parts: &http::request::Parts) -> Pin<Box<dyn Future<Output = Option<String>> + Send + '_>>
where
    U: laravel::auth::Authenticatable + laravel::model::Model,
{
    Box::pin(async move {
        let auth = auth_of::<U>(parts).await?;
        let id = auth.id().await.ok()??;
        Some(match serde_json::to_value(id).ok()? {
            Value::String(id) => id,
            id => id.to_string(),
        })
    })
}
