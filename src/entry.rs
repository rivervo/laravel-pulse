//! `Entry` and `Value`: what recorders hand to Pulse.

use serde::{Deserialize, Serialize};

/// An aggregation Pulse keeps for an entry in `pulse_aggregates`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Aggregate {
    /// `count`.
    Count,
    /// `min`.
    Min,
    /// `max`.
    Max,
    /// `sum`.
    Sum,
    /// `avg`.
    Avg,
}

impl Aggregate {
    /// Every aggregate, in PHP's order.
    pub const ALL: [Self; 5] = [Self::Count, Self::Min, Self::Max, Self::Sum, Self::Avg];

    /// The name stored in the `aggregate` column.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Count => "count",
            Self::Min => "min",
            Self::Max => "max",
            Self::Sum => "sum",
            Self::Avg => "avg",
        }
    }

    /// The aggregate with this name.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|aggregate| aggregate.as_str() == name)
    }
}

impl std::fmt::Display for Aggregate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A recorded entry: a row of `pulse_entries` and the aggregates it adds to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Seconds since the epoch.
    pub timestamp: i64,
    /// The entry's type, such as `slow_request`.
    pub r#type: String,
    /// The entry's key, such as the route.
    pub key: String,
    /// The entry's value, such as the duration.
    pub value: Option<i64>,
    pub(crate) aggregations: Vec<Aggregate>,
    pub(crate) only_buckets: bool,
}

impl Entry {
    /// A new entry: `new Entry(...)`.
    #[must_use]
    pub fn new(timestamp: i64, r#type: impl Into<String>, key: impl Into<String>, value: Option<i64>) -> Self {
        Self {
            timestamp,
            r#type: r#type.into(),
            key: key.into(),
            value,
            aggregations: Vec::new(),
            only_buckets: false,
        }
    }

    /// The aggregations to keep.
    #[must_use]
    pub fn aggregations(&self) -> &[Aggregate] {
        &self.aggregations
    }

    /// Whether only the aggregates are stored: `isOnlyBuckets()`.
    #[must_use]
    pub const fn is_only_buckets(&self) -> bool {
        self.only_buckets
    }
}

/// A value: a row of `pulse_values`, which keeps the latest value per type and key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Value {
    /// Seconds since the epoch.
    pub timestamp: i64,
    /// The value's type, such as `system`.
    pub r#type: String,
    /// The value's key, such as the server.
    pub key: String,
    /// The value.
    pub value: String,
}

impl Value {
    /// A new value: `new Value(...)`.
    #[must_use]
    pub fn new(timestamp: i64, r#type: impl Into<String>, key: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            timestamp,
            r#type: r#type.into(),
            key: key.into(),
            value: value.into(),
        }
    }
}

/// An entry or a value waiting to be ingested.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Item {
    /// An [`Entry`].
    Entry(Entry),
    /// A [`Value`].
    Value(Value),
}

impl Item {
    /// The item's type.
    #[must_use]
    pub fn r#type(&self) -> &str {
        match self {
            Self::Entry(entry) => &entry.r#type,
            Self::Value(value) => &value.r#type,
        }
    }

    /// The item's key.
    #[must_use]
    pub fn key(&self) -> &str {
        match self {
            Self::Entry(entry) => &entry.key,
            Self::Value(value) => &value.key,
        }
    }
}

/// The entry that [`Pulse::record`](crate::Pulse::record) returns. Choose its aggregates, as
/// `->max()->count()` does in PHP; the entry is buffered when this is dropped, at the end of the
/// statement:
///
/// ```ignore
/// Pulse::record("user_sale", user.id.to_string(), Some(amount)).sum().count();
/// ```
#[derive(Debug)]
pub struct PendingEntry {
    pub(crate) entry: Option<Entry>,
}

impl PendingEntry {
    fn aggregate(mut self, aggregate: Aggregate) -> Self {
        if let Some(entry) = &mut self.entry {
            entry.aggregations.push(aggregate);
        }
        self
    }

    /// Keeps the count: `count()`.
    pub fn count(self) -> Self {
        self.aggregate(Aggregate::Count)
    }

    /// Keeps the minimum: `min()`.
    pub fn min(self) -> Self {
        self.aggregate(Aggregate::Min)
    }

    /// Keeps the maximum: `max()`.
    pub fn max(self) -> Self {
        self.aggregate(Aggregate::Max)
    }

    /// Keeps the sum: `sum()`.
    pub fn sum(self) -> Self {
        self.aggregate(Aggregate::Sum)
    }

    /// Keeps the average: `avg()`.
    pub fn avg(self) -> Self {
        self.aggregate(Aggregate::Avg)
    }

    /// Stores only the aggregates, not the entry: `onlyBuckets()`.
    pub fn only_buckets(mut self) -> Self {
        if let Some(entry) = &mut self.entry {
            entry.only_buckets = true;
        }
        self
    }

    /// Records the entry at another time, in seconds since the epoch: PHP's `timestamp` argument.
    pub fn at(mut self, timestamp: i64) -> Self {
        if let Some(entry) = &mut self.entry {
            entry.timestamp = timestamp;
        }
        self
    }
}

impl Drop for PendingEntry {
    fn drop(&mut self) {
        if let Some(entry) = self.entry.take() {
            crate::pulse::push(Item::Entry(entry));
        }
    }
}

/// The value that [`Pulse::set`](crate::Pulse::set) returns; it's buffered when this is dropped.
#[derive(Debug)]
pub struct PendingValue {
    pub(crate) value: Option<Value>,
}

impl PendingValue {
    /// Sets the value at another time, in seconds since the epoch.
    pub fn at(mut self, timestamp: i64) -> Self {
        if let Some(value) = &mut self.value {
            value.timestamp = timestamp;
        }
        self
    }
}

impl Drop for PendingValue {
    fn drop(&mut self) {
        if let Some(value) = self.value.take() {
            crate::pulse::push(Item::Value(value));
        }
    }
}
