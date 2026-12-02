//! The events `pulse:check` dispatches: `Events\SharedBeat` and `Events\IsolatedBeat`.

use laravel::event::Event;

/// Dispatched every second on each server that runs `pulse:check`: `SharedBeat`. Listen to it
/// to record something on every server.
#[derive(Debug, Clone, Event)]
pub struct SharedBeat {
    /// The beat's time, in seconds since the epoch.
    pub time: i64,
    /// The `pulse:check` process, a random string.
    pub instance: String,
}

/// Dispatched every second on only one of the servers that run `pulse:check`, the one holding the
/// lock: `IsolatedBeat`. Listen to it to record something once for the whole application.
#[derive(Debug, Clone, Event)]
pub struct IsolatedBeat {
    /// The beat's time, in seconds since the epoch.
    pub time: i64,
}
