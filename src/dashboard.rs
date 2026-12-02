//! The dashboard: `dashboard.blade.php` and its cards, rendered on the server. PHP's cards are
//! Livewire components; Laravel Rust has no Livewire, so each card renders in the page, the
//! period and sort selectors are links and forms, the page refreshes its cards every 5 seconds,
//! and the graphs are inline SVG instead of Chart.js canvases.

use std::fmt::Write as _;
use std::time::Duration;

use indexmap::IndexMap;
use serde_json::Value;

use crate::Pulse;
use crate::config::{
    self, ExceptionsConfig, QueuesConfig, SlowJobsConfig, SlowOutgoingRequestsConfig, SlowQueriesConfig,
    SlowRequestsConfig, UserJobsConfig, UserRequestsConfig,
};
use crate::entry::Aggregate;
use crate::recorders::threshold;
use crate::storage::Graph;

/// HTML-escapes text.
pub(crate) fn e(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#039;")
}

/// The query string: the period and each card's sort.
#[derive(Debug, Clone, Default)]
pub(crate) struct Query(pub(crate) IndexMap<String, String>);

impl Query {
    pub(crate) fn parse(query: Option<&str>) -> Self {
        let mut values = IndexMap::new();
        for pair in query.unwrap_or_default().split('&').filter(|pair| !pair.is_empty()) {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            values.insert(decode(key), decode(value));
        }
        Self(values)
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    /// The query with one value changed.
    fn with(&self, key: &str, value: Option<&str>) -> String {
        let mut values = self.0.clone();
        match value {
            Some(value) => {
                values.insert(key.to_owned(), value.to_owned());
            }
            None => {
                values.shift_remove(key);
            }
        }
        if values.is_empty() {
            return "?".to_owned();
        }
        let pairs: Vec<String> = values
            .iter()
            .map(|(key, value)| format!("{}={}", encode(key), encode(value)))
            .collect();
        format!("?{}", pairs.join("&"))
    }
}

fn decode(value: &str) -> String {
    let bytes = value.replace('+', " ").into_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let Ok(byte) = u8::from_str_radix(&String::from_utf8_lossy(&bytes[index + 1..index + 3]), 16)
        {
            out.push(byte);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (byte as char).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// `HasPeriod`: the selected period.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Period {
    Hour,
    SixHours,
    Day,
    Week,
}

impl Period {
    fn parse(value: Option<&str>) -> Self {
        match value {
            Some("6_hours") => Self::SixHours,
            Some("24_hours") => Self::Day,
            Some("7_days") => Self::Week,
            _ => Self::Hour,
        }
    }

    /// `periodAsInterval()`.
    pub(crate) const fn interval(self) -> Duration {
        Duration::from_secs(
            3600 * match self {
                Self::Hour => 1,
                Self::SixHours => 6,
                Self::Day => 24,
                Self::Week => 168,
            },
        )
    }

    /// `periodForHumans()`.
    const fn for_humans(self) -> &'static str {
        match self {
            Self::Hour => "hour",
            Self::SixHours => "6 hours",
            Self::Day => "24 hours",
            Self::Week => "7 days",
        }
    }

    const fn value(self) -> &'static str {
        match self {
            Self::Hour => "1_hour",
            Self::SixHours => "6_hours",
            Self::Day => "24_hours",
            Self::Week => "7_days",
        }
    }
}

/// `number_format()`: whole numbers with thousands separators.
fn number(value: f64) -> String {
    #[allow(clippy::cast_possible_truncation)]
    let rounded = value.round() as i64;
    let digits = rounded.unsigned_abs().to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    if rounded < 0 { format!("-{out}") } else { out }
}

/// The friendly size of the servers card: MB, GB or TB.
fn friendly_size(mb: f64, precision: usize) -> String {
    if mb >= 1024.0 * 1024.0 {
        format!("{:.precision$}TB", mb / 1024.0 / 1024.0)
    } else if mb >= 1024.0 {
        format!("{:.precision$}GB", mb / 1024.0)
    } else {
        format!("{mb:.precision$}MB")
    }
}

/// `CarbonImmutable::diffForHumans()` of a past timestamp.
fn ago(timestamp: i64) -> String {
    let seconds = (crate::recorders::now() - timestamp).max(0);
    let (amount, unit) = match seconds {
        0..60 => (seconds, "second"),
        60..3600 => (seconds / 60, "minute"),
        3600..86_400 => (seconds / 3600, "hour"),
        86_400..604_800 => (seconds / 86_400, "day"),
        604_800..2_629_746 => (seconds / 604_800, "week"),
        2_629_746..31_556_952 => (seconds / 2_629_746, "month"),
        _ => (seconds / 31_556_952, "year"),
    };
    let amount = amount.max(1);
    format!("{amount} {unit}{} ago", if amount == 1 { "" } else { "s" })
}

fn count_cell(count: f64, sample_rate: f64) -> String {
    if sample_rate < 1.0 && sample_rate > 0.0 {
        format!(
            "<span title=\"Sample rate: {sample_rate}, Raw value: {}\">~{}</span>",
            number(count),
            number(count * (1.0 / sample_rate))
        )
    } else {
        number(count)
    }
}

fn slowest_cell(slowest: Option<f64>) -> String {
    match slowest {
        None => "<strong>Unknown</strong>".to_owned(),
        Some(value) if value < 1.0 => "<strong>&lt;1</strong> ms".to_owned(),
        Some(value) => format!("<strong>{}</strong> ms", number(value)),
    }
}

const NO_RESULTS: &str = r#"<div class="h-full flex flex-col items-center justify-center p-4"><svg xmlns="http://www.w3.org/2000/svg" fill="none" viewBox="0 0 24 24" stroke-width="1.5" class="h-8 w-8 stroke-gray-300 dark:stroke-gray-700"><path stroke-linecap="round" stroke-linejoin="round" d="M3 12h4l3-9 4 18 3-9h4" /></svg><p class="mt-2 text-sm text-gray-400 dark:text-gray-600">No results</p></div>"#;

const TH: &str = "text-xs text-gray-500 uppercase py-2 first:pl-3 last:pr-3 px-1 @sm:px-3 default:text-left";
const TD: &str = "first:rounded-l-md last:rounded-r-md text-sm bg-gray-50 dark:bg-gray-800/50 first:pl-3 last:pr-3 px-1 @sm:px-3 py-3";
const TD_NUMERIC: &str = "first:rounded-l-md last:rounded-r-md text-sm bg-gray-50 dark:bg-gray-800/50 first:pl-3 last:pr-3 px-1 @sm:px-3 py-3 text-right tabular-nums whitespace-nowrap";

/// `x-pulse::card` with its header and scrolling body.
struct Card<'a> {
    id: &'a str,
    name: String,
    details: String,
    cols: &'a str,
    rows: u8,
    actions: String,
    body: String,
}

impl Card<'_> {
    fn render(&self) -> String {
        let actions = if self.actions.is_empty() {
            String::new()
        } else {
            format!(
                r#"<div class="flex flex-grow"><div class="w-full flex items-center gap-4">{}</div></div>"#,
                self.actions
            )
        };
        format!(
            r#"<section id="{id}" class="@container flex flex-col p-3 sm:p-6 bg-white dark:bg-gray-900 text-gray-900 dark:text-gray-100 rounded-xl shadow-sm ring-1 ring-gray-900/5 default:col-span-full default:lg:col-span-{cols} default:row-span-{rows}">
<header class="flex flex-wrap justify-between items-center gap-4 mb-3 @md:mb-6"><div class="flex-1 basis-0 flex-grow-[10000] max-w-full"><div class="flex overflow-hidden gap-2 items-start"><hgroup class="flex flex-wrap items-baseline gap-x-2 overflow-hidden"><h2 class="text-base font-bold text-gray-600 dark:text-gray-300 truncate" title="{name}">{name}</h2><p class="text-gray-400 dark:text-gray-600 font-medium truncate"><small class="text-xs">{details}</small></p></hgroup></div></div>{actions}</header>
<div class="@container/scroll-wrapper flex-grow flex w-full overflow-hidden basis-56"><div class="flex-grow basis-full overflow-y-auto space-y-1">{body}</div></div>
</section>"#,
            id = self.id,
            cols = self.cols,
            rows = self.rows,
            name = e(&self.name),
            details = e(&self.details),
            body = self.body,
        )
    }
}

/// `x-pulse::select`, as a form that keeps the rest of the query.
fn select(query: &Query, name: &str, label: &str, options: &[(&str, &str)], selected: &str) -> String {
    let mut hidden = String::new();
    for (key, value) in &query.0 {
        if key != name {
            let _ = write!(
                hidden,
                r#"<input type="hidden" name="{}" value="{}">"#,
                e(key),
                e(value)
            );
        }
    }
    let mut choices = String::new();
    for (value, text) in options {
        let _ = write!(
            choices,
            r#"<option value="{}"{}>{}</option>"#,
            e(value),
            if *value == selected { " selected" } else { "" },
            e(text)
        );
    }
    format!(
        r#"<form method="get" class="flex border border-gray-200 dark:border-gray-700 overflow-hidden rounded-md focus-within:ring">{hidden}<label class="px-3 border-r border-inherit bg-gray-100 dark:bg-gray-800/50 text-xs sm:text-sm text-gray-600 dark:text-gray-300 whitespace-nowrap flex items-center">{label}</label><select name="{name}" data-submit-on-change class="overflow-ellipsis w-full border-0 pl-3 pr-8 py-1 bg-gray-50 dark:bg-gray-800 text-gray-700 dark:text-gray-300 text-xs sm:text-sm shadow-none focus:ring-0">{choices}</select></form>"#,
        label = e(label),
        name = e(name),
    )
}

fn table(columns: &[(&str, &str)], widths: &[&str], rows: &[Vec<(String, String)>]) -> String {
    let mut html = String::from(r#"<table class="w-full"><colgroup>"#);
    for width in widths {
        let _ = write!(html, r#"<col width="{width}" />"#);
    }
    html.push_str(r#"</colgroup><thead class="sticky z-10 top-0 bg-white dark:bg-gray-900"><tr>"#);
    for (name, class) in columns {
        let _ = write!(html, r#"<th class="{TH} {class}">{name}</th>"#);
    }
    html.push_str("</tr></thead><tbody>");
    for row in rows.iter().take(100) {
        html.push_str(r#"<tr class="h-2 first:h-0"></tr><tr>"#);
        for (class, cell) in row {
            let _ = write!(html, r#"<td class="{class}">{cell}</td>"#);
        }
        html.push_str("</tr>");
    }
    html.push_str("</tbody></table>");
    if rows.len() > 100 {
        html.push_str(r#"<div class="mt-2 text-xs text-gray-400 text-center">Limited to 100 entries</div>"#);
    }
    html
}

fn method_badge(method: &str) -> String {
    let colors = match method {
        "GET" | "OPTIONS" => {
            "text-purple-400 dark:text-purple-300 bg-purple-50 dark:bg-purple-900 border-purple-200 dark:border-purple-700"
        }
        "POST" | "PUT" | "PATCH" => {
            "text-blue-400 dark:text-blue-300 bg-blue-50 dark:bg-blue-900 border-blue-200 dark:border-blue-700"
        }
        "DELETE" => "text-red-400 dark:text-red-300 bg-red-50 dark:bg-red-900 border-red-200 dark:border-red-700",
        _ => "text-gray-400 dark:text-gray-100 bg-gray-50 dark:bg-gray-700 border-gray-200 dark:border-gray-500",
    };
    format!(
        r#"<span class="text-xs font-mono px-1 border rounded font-semibold {colors}">{}</span>"#,
        e(method)
    )
}

/// An SVG line chart of graph points, in place of PHP's Chart.js canvases.
fn chart(lines: &[(&str, Vec<Option<f64>>)], max: Option<f64>, class: &str) -> String {
    let highest = max.unwrap_or_else(|| {
        lines
            .iter()
            .flat_map(|(_, points)| points.iter().flatten().copied())
            .fold(0.0_f64, f64::max)
    });
    let highest = if highest > 0.0 { highest } else { 1.0 };
    let mut svg = format!(
        r#"<svg class="{class}" viewBox="0 0 100 40" preserveAspectRatio="none" xmlns="http://www.w3.org/2000/svg">"#
    );
    for (color, points) in lines {
        let count = points.len().max(2) - 1;
        #[allow(clippy::cast_precision_loss)]
        let path: Vec<String> = points
            .iter()
            .enumerate()
            .map(|(index, value)| {
                let x = index as f64 * 100.0 / count as f64;
                let y = 39.0 - value.unwrap_or(0.0).min(highest) / highest * 38.0;
                format!("{x:.2},{y:.2}")
            })
            .collect();
        let _ = write!(
            svg,
            r#"<polyline fill="none" stroke="{color}" stroke-width="1.5" vector-effect="non-scaling-stroke" points="{}" />"#,
            path.join(" ")
        );
    }
    svg.push_str("</svg>");
    svg
}

fn points(graph: Option<&IndexMap<String, Option<f64>>>) -> Vec<Option<f64>> {
    graph
        .map(|points| points.values().copied().collect())
        .unwrap_or_default()
}

fn details(threshold: u64, thresholds: &[(String, u64)], period: Period) -> String {
    if thresholds.is_empty() {
        format!("{threshold}ms threshold, past {}", period.for_humans())
    } else {
        format!("past {}", period.for_humans())
    }
}

fn decode_key(key: Option<&str>) -> Vec<Option<String>> {
    key.and_then(|key| serde_json::from_str::<Vec<Value>>(key).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|value| value.as_str().map(str::to_owned))
        .collect()
}

/// `Livewire\Servers`.
async fn servers(period: Period) -> laravel::Result<String> {
    let graphs = Pulse::graph(&["cpu", "memory"], Aggregate::Avg, period.interval()).await?;
    let systems = Pulse::values("system", None).await?;
    let mut servers: Vec<(String, Value, i64)> = systems
        .into_iter()
        .filter_map(|(slug, system)| {
            serde_json::from_str::<Value>(&system.value)
                .ok()
                .map(|value| (slug, value, system.timestamp))
        })
        .collect();
    servers.sort_by(|a, b| a.1["name"].as_str().cmp(&b.1["name"].as_str()));
    if servers.is_empty() {
        return Ok(String::new());
    }
    let padding = if servers.len() > 1 { "py-2" } else { "" };
    let mut html = String::from(
        r#"<section class="overflow-x-auto pb-px default:col-span-full default:lg:col-span-full default:row-span-1"><div class="grid grid-cols-[max-content,minmax(max-content,1fr),max-content,minmax(min-content,2fr),max-content,minmax(min-content,2fr),minmax(max-content,1fr)]"><div></div><div></div><div class="text-xs uppercase text-left text-gray-500 dark:text-gray-400 font-bold">CPU</div><div></div><div class="text-xs uppercase text-left text-gray-500 dark:text-gray-400 font-bold">Memory</div><div></div><div class="text-xs uppercase text-left text-gray-500 dark:text-gray-400 font-bold">Storage</div>"#,
    );
    let now = crate::recorders::now();
    for (slug, system, updated_at) in servers {
        let recent = updated_at > now - 30;
        let fade = if recent { "" } else { "opacity-25 animate-pulse" };
        let graph = graphs.get(&slug);
        #[allow(clippy::cast_precision_loss)]
        let memory_total = system["memory_total"].as_i64().unwrap_or(0) as f64;
        #[allow(clippy::cast_precision_loss)]
        let memory_used = system["memory_used"].as_i64().unwrap_or(0) as f64;
        let indicator = if recent {
            r#"<div class="w-5 flex justify-center mr-1"><div class="h-1 w-1 bg-green-500 rounded-full animate-pulse"></div></div>"#
        } else {
            r#"<div class="w-5 h-5 mr-1 text-red-500 text-center">&#x2715;</div>"#
        };
        let _ = write!(
            html,
            r#"<div class="flex items-center {padding}" title="{ago}">{indicator}</div>
<div class="flex items-center pr-8 xl:pr-12 {padding} {fade}"><span class="text-base font-bold text-gray-600 dark:text-gray-300">{name}</span></div>
<div class="flex items-center {padding} {fade}"><div class="text-xl font-bold text-gray-700 dark:text-gray-200 w-14 whitespace-nowrap tabular-nums">{cpu}%</div></div>
<div class="flex items-center pr-8 xl:pr-12 {padding} {fade}"><div class="w-full min-w-[5rem] max-w-xs h-9 relative">{cpu_chart}</div></div>
<div class="flex items-center {padding} {fade}"><div class="w-36 flex-shrink-0 whitespace-nowrap tabular-nums"><span class="text-xl font-bold text-gray-700 dark:text-gray-200">{memory_used}</span> <span class="text-sm font-medium text-gray-500 dark:text-gray-400">/ {memory_total}</span></div></div>
<div class="flex items-center pr-8 xl:pr-12 {padding} {fade}"><div class="w-full min-w-[5rem] max-w-xs h-9 relative">{memory_chart}</div></div>
<div class="flex items-center gap-8 {padding} {fade}">"#,
            ago = e(&ago(updated_at)),
            name = e(system["name"].as_str().unwrap_or(&slug)),
            cpu = system["cpu"].as_i64().unwrap_or(0),
            cpu_chart = chart(
                &[("#9333ea", points(graph.and_then(|graph| graph.get("cpu"))))],
                Some(100.0),
                "w-full h-9 ring-1 ring-gray-900/5 bg-white dark:bg-gray-900 rounded-md shadow-sm"
            ),
            memory_used = friendly_size(memory_used, 1),
            memory_total = friendly_size(memory_total, 1),
            memory_chart = chart(
                &[("#9333ea", points(graph.and_then(|graph| graph.get("memory"))))],
                Some(memory_total),
                "w-full h-9 ring-1 ring-gray-900/5 bg-white dark:bg-gray-900 rounded-md shadow-sm"
            ),
        );
        for storage in system["storage"].as_array().into_iter().flatten() {
            #[allow(clippy::cast_precision_loss)]
            let used = storage["used"].as_i64().unwrap_or(0) as f64;
            #[allow(clippy::cast_precision_loss)]
            let total = storage["total"].as_i64().unwrap_or(0) as f64;
            let percent = if total > 0.0 { used / total * 100.0 } else { 0.0 };
            let _ = write!(
                html,
                r##"<div class="flex items-center gap-4" title="Directory: {directory}"><div class="whitespace-nowrap tabular-nums"><span class="text-xl font-bold text-gray-700 dark:text-gray-200">{used}</span> <span class="text-sm font-medium text-gray-500 dark:text-gray-400">/ {total}</span></div><svg class="h-8 w-8" viewBox="0 0 36 36"><circle cx="18" cy="18" r="15.9" fill="none" stroke="#e5e7eb" stroke-width="4" /><circle cx="18" cy="18" r="15.9" fill="none" stroke="#9333ea" stroke-width="4" stroke-dasharray="{percent:.1} 100" transform="rotate(-90 18 18)" pathLength="100" /></svg></div>"##,
                directory = e(storage["directory"].as_str().unwrap_or_default()),
                used = friendly_size(used, 0),
                total = friendly_size(total, 0),
            );
        }
        html.push_str("</div>");
    }
    html.push_str("</div></section>");
    Ok(html)
}

/// `Livewire\Usage`.
async fn usage(period: Period, query: &Query) -> laravel::Result<String> {
    let selected = match query.get("usage") {
        Some("slow_requests") => "slow_requests",
        Some("jobs") => "jobs",
        _ => "requests",
    };
    let (kind, name, sample_rate) = match selected {
        "slow_requests" => (
            "slow_user_request",
            "Top 10 Users Experiencing Slow Endpoints",
            config::get::<SlowRequestsConfig>().sample_rate,
        ),
        "jobs" => (
            "user_job",
            "Top 10 Users Dispatching Jobs",
            config::get::<UserJobsConfig>().sample_rate,
        ),
        _ => (
            "user_request",
            "Top 10 Users Making Requests",
            config::get::<UserRequestsConfig>().sample_rate,
        ),
    };
    let counts = Pulse::aggregate(kind, &[Aggregate::Count], period.interval(), None, "desc", 10).await?;
    let keys: Vec<String> = counts.iter().filter_map(|row| row.key.clone()).collect();
    let users = crate::users::load(&keys).await;
    let details = if selected == "slow_requests" {
        let slow = config::get::<SlowRequestsConfig>();
        details(slow.threshold, &slow.thresholds, period)
    } else {
        format!("past {}", period.for_humans())
    };
    let body = if counts.is_empty() {
        NO_RESULTS.to_owned()
    } else {
        let mut html =
            String::from(r#"<div class="grid grid-cols-1 @lg:grid-cols-2 @3xl:grid-cols-3 @6xl:grid-cols-4 gap-2">"#);
        for row in &counts {
            let key = row.key.clone().unwrap_or_default();
            let Some(user) = users.get(&key) else { continue };
            let _ = write!(
                html,
                r#"<div class="flex items-center justify-between p-3 gap-3 bg-gray-50 dark:bg-gray-800/50 rounded"><div class="flex items-center gap-3 overflow-hidden"><img height="32" width="32" src="{avatar}" loading="lazy" class="rounded-full"><div class="overflow-hidden"><div class="text-sm text-gray-900 dark:text-gray-100 font-medium truncate" title="{name}">{name}</div><div class="text-xs text-gray-500 dark:text-gray-400 truncate" title="{extra}">{extra}</div></div></div><div class="text-xl text-gray-900 dark:text-gray-100 font-bold tabular-nums">{count}</div></div>"#,
                avatar = e(&user.avatar),
                name = e(&user.name),
                extra = e(&user.extra),
                count = count_cell(row.count.unwrap_or(0.0), sample_rate),
            );
        }
        html.push_str("</div>");
        html
    };
    Ok(Card {
        id: "usage",
        name: name.to_owned(),
        details,
        cols: "4",
        rows: 2,
        actions: select(
            query,
            "usage",
            "Top 10 users",
            &[
                ("requests", "making requests"),
                ("slow_requests", "experiencing slow endpoints"),
                ("jobs", "dispatching jobs"),
            ],
            selected,
        ),
        body,
    }
    .render())
}

/// The Queues card's lines: the reading, its label, and its color.
const QUEUE_LINES: [(&str, &str, &str); 5] = [
    ("queued", "Queued", "rgba(107,114,128,0.5)"),
    ("processing", "Processing", "rgba(147,51,234,0.5)"),
    ("released", "Released", "#eab308"),
    ("processed", "Processed", "#9333ea"),
    ("failed", "Failed", "#e11d48"),
];

/// The legend colors of the Queues card, as classes in the page's stylesheet rather than inline
/// `style` attributes, which a Content Security Policy blocks.
fn queue_legend_css() -> String {
    QUEUE_LINES
        .iter()
        .map(|(kind, _, color)| format!(".pulse-queue-{kind}{{background:{color}}}"))
        .collect()
}

/// `Livewire\Queues`.
async fn queues(period: Period) -> laravel::Result<String> {
    let graph: Graph = Pulse::graph(
        &["queued", "processing", "processed", "released", "failed"],
        Aggregate::Count,
        period.interval(),
    )
    .await?;
    let connections: std::collections::HashSet<&str> = graph
        .keys()
        .map(|queue| queue.split(':').next().unwrap_or_default())
        .collect();
    let show_connection = connections.len() > 1;
    let mut legend = String::from(r#"<div class="flex flex-wrap gap-4">"#);
    for (kind, label, _) in QUEUE_LINES {
        let _ = write!(
            legend,
            r#"<div class="flex items-center gap-2 text-xs text-gray-600 dark:text-gray-400 font-medium"><div class="h-0.5 w-3 rounded-full pulse-queue-{kind}"></div>{label}</div>"#
        );
    }
    legend.push_str("</div>");
    let body = if graph.is_empty() {
        NO_RESULTS.to_owned()
    } else {
        let mut html = String::from(r#"<div class="grid gap-3 mx-px mb-px">"#);
        for (queue, readings) in &graph {
            let label = if show_connection {
                queue.clone()
            } else {
                queue
                    .split_once(':')
                    .map_or(queue.as_str(), |(_, name)| name)
                    .to_owned()
            };
            let lines: Vec<(&str, Vec<Option<f64>>)> = QUEUE_LINES
                .iter()
                .map(|(kind, _, color)| (*color, points(readings.get(*kind))))
                .collect();
            let _ = write!(
                html,
                r#"<div><h3 class="font-bold text-gray-700 dark:text-gray-300">{}</h3><div class="mt-3 relative">{}</div></div>"#,
                e(&label),
                chart(&lines, None, "w-full h-14")
            );
        }
        html.push_str("</div>");
        html
    };
    let _ = config::get::<QueuesConfig>();
    Ok(Card {
        id: "queues",
        name: "Queues".to_owned(),
        details: format!("past {}", period.for_humans()),
        cols: "4",
        rows: 1,
        actions: legend,
        body,
    }
    .render())
}

/// `Livewire\Cache`.
async fn cache(period: Period) -> laravel::Result<String> {
    let totals = Pulse::aggregate_totals(&["cache_hit", "cache_miss"], Aggregate::Count, period.interval()).await?;
    let keys = Pulse::aggregate_types(
        &["cache_hit", "cache_miss"],
        Aggregate::Count,
        period.interval(),
        None,
        "desc",
        101,
    )
    .await?;
    let hits = totals.get("cache_hit").copied().unwrap_or(0.0);
    let misses = totals.get("cache_miss").copied().unwrap_or(0.0);
    let rate = |hits: f64, misses: f64| {
        if hits + misses > 0.0 {
            format!("{:.2}%", hits / (hits + misses) * 100.0)
        } else {
            "0%".to_owned()
        }
    };
    let body = if hits + misses == 0.0 {
        NO_RESULTS.to_owned()
    } else {
        let mut html = format!(
            r#"<div class="flex flex-col gap-6"><div class="grid grid-cols-3 gap-3 text-center"><div class="flex flex-col justify-center @sm:block"><span class="text-xl uppercase font-bold text-gray-700 dark:text-gray-300 tabular-nums">{}</span><span class="text-xs uppercase font-bold text-gray-500 dark:text-gray-400">Hits</span></div><div class="flex flex-col justify-center @sm:block"><span class="text-xl uppercase font-bold text-gray-700 dark:text-gray-300 tabular-nums">{}</span><span class="text-xs uppercase font-bold text-gray-500 dark:text-gray-400">Misses</span></div><div class="flex flex-col justify-center @sm:block"><span class="text-xl uppercase font-bold text-gray-700 dark:text-gray-300 tabular-nums">{}</span><span class="text-xs uppercase font-bold text-gray-500 dark:text-gray-400">Hit Rate</span></div></div>"#,
            number(hits),
            number(misses),
            rate(hits, misses)
        );
        let rows: Vec<Vec<(String, String)>> = keys
            .iter()
            .map(|row| {
                let hits = row.types.get("cache_hit").copied().flatten().unwrap_or(0.0);
                let misses = row.types.get("cache_miss").copied().flatten().unwrap_or(0.0);
                vec![
                    (
                        format!("{TD} max-w-[1px]"),
                        format!(
                            r#"<code class="block text-xs text-gray-900 dark:text-gray-100 truncate">{}</code>"#,
                            e(row.key.as_deref().unwrap_or_default())
                        ),
                    ),
                    (
                        format!("{TD_NUMERIC} text-gray-700 dark:text-gray-300 font-bold"),
                        number(hits),
                    ),
                    (
                        format!("{TD_NUMERIC} text-gray-700 dark:text-gray-300 font-bold"),
                        number(misses),
                    ),
                    (
                        format!("{TD_NUMERIC} text-gray-700 dark:text-gray-300 font-bold"),
                        rate(hits, misses),
                    ),
                ]
            })
            .collect();
        html.push_str(&table(
            &[
                ("Key", ""),
                ("Hits", "text-right"),
                ("Misses", "text-right"),
                ("Hit Rate", "text-right whitespace-nowrap"),
            ],
            &["100%", "0%", "0%", "0%"],
            &rows,
        ));
        html.push_str("</div>");
        html
    };
    Ok(Card {
        id: "cache",
        name: "Cache".to_owned(),
        details: format!("past {}", period.for_humans()),
        cols: "4",
        rows: 1,
        actions: String::new(),
        body,
    }
    .render())
}

fn sort(query: &Query, name: &str, options: &[(&str, &str)]) -> (Aggregate, String) {
    let selected = query
        .get(name)
        .filter(|value| options.iter().any(|(option, _)| option == value))
        .unwrap_or(options[0].0)
        .to_owned();
    let aggregate = match selected.as_str() {
        "count" => Aggregate::Count,
        _ => Aggregate::Max,
    };
    (aggregate, selected)
}

/// `Livewire\SlowQueries`.
async fn slow_queries(period: Period, query: &Query) -> laravel::Result<String> {
    let config = config::get::<SlowQueriesConfig>();
    let options = [("slowest", "slowest"), ("count", "count")];
    let (order_by, selected) = sort(query, "slow-queries", &options);
    let rows = Pulse::aggregate(
        "slow_query",
        &[Aggregate::Max, Aggregate::Count],
        period.interval(),
        Some(order_by),
        "desc",
        101,
    )
    .await?;
    let body = if rows.is_empty() {
        NO_RESULTS.to_owned()
    } else {
        let rows: Vec<Vec<(String, String)>> = rows
            .iter()
            .map(|row| {
                let key = decode_key(row.key.as_deref());
                let sql = key.first().cloned().flatten().unwrap_or_default();
                let location = key.get(1).cloned().flatten();
                let mut cell = format!(
                    r#"<div class="flex flex-col"><code class="block text-xs text-gray-900 dark:text-gray-100 truncate" title="{0}">{0}</code>"#,
                    e(&sql)
                );
                if let Some(location) = location.filter(|location| !location.is_empty()) {
                    let _ = write!(cell, r#"<p class="text-xs text-gray-500 dark:text-gray-400 truncate" title="{0}">{0}</p>"#, e(&location));
                }
                if !config.thresholds.is_empty() {
                    let _ = write!(cell, r#"<p class="text-xs text-gray-500 dark:text-gray-400">{}ms threshold</p>"#, threshold(config.threshold, &config.thresholds, &sql));
                }
                cell.push_str("</div>");
                vec![
                    (format!("{TD} !p-0 truncate max-w-[1px]"), cell),
                    (format!("{TD_NUMERIC} text-gray-700 dark:text-gray-300 font-bold"), count_cell(row.count.unwrap_or(0.0), config.sample_rate)),
                    (format!("{TD_NUMERIC} text-gray-700 dark:text-gray-300"), slowest_cell(row.max)),
                ]
            })
            .collect();
        table(
            &[("Query", ""), ("Count", "text-right"), ("Slowest", "text-right")],
            &["100%", "0%", "0%"],
            &rows,
        )
    };
    Ok(Card {
        id: "slow-queries",
        name: "Slow Queries".to_owned(),
        details: details(config.threshold, &config.thresholds, period),
        cols: "8",
        rows: 1,
        actions: select(query, "slow-queries", "Sort by", &options, &selected),
        body,
    }
    .render())
}

/// `Livewire\Exceptions`.
async fn exceptions(period: Period, query: &Query) -> laravel::Result<String> {
    let config = config::get::<ExceptionsConfig>();
    let options = [("count", "count"), ("latest", "latest")];
    let selected = query
        .get("exceptions")
        .filter(|value| *value == "latest")
        .unwrap_or("count")
        .to_owned();
    let order_by = if selected == "latest" {
        Aggregate::Max
    } else {
        Aggregate::Count
    };
    let rows = Pulse::aggregate(
        "exception",
        &[Aggregate::Max, Aggregate::Count],
        period.interval(),
        Some(order_by),
        "desc",
        101,
    )
    .await?;
    let body = if rows.is_empty() {
        NO_RESULTS.to_owned()
    } else {
        let rows: Vec<Vec<(String, String)>> = rows
            .iter()
            .map(|row| {
                let key = decode_key(row.key.as_deref());
                let class = key.first().cloned().flatten().unwrap_or_default();
                let location = key.get(1).cloned().flatten();
                let mut cell = format!(
                    r#"<code class="block text-xs text-gray-900 dark:text-gray-100 truncate" title="{0}">{0}</code>"#,
                    e(&class)
                );
                if let Some(location) = location {
                    let _ = write!(
                        cell,
                        r#"<p class="mt-1 text-xs text-gray-500 dark:text-gray-400 truncate" title="{0}">{0}</p>"#,
                        e(&location)
                    );
                }
                #[allow(clippy::cast_possible_truncation)]
                let latest = row.max.map_or_else(String::new, |max| ago(max as i64));
                vec![
                    (format!("{TD} overflow-hidden max-w-[1px]"), cell),
                    (format!("{TD_NUMERIC} text-gray-700 dark:text-gray-300"), e(&latest)),
                    (
                        format!("{TD_NUMERIC} text-gray-700 dark:text-gray-300 font-bold"),
                        count_cell(row.count.unwrap_or(0.0), config.sample_rate),
                    ),
                ]
            })
            .collect();
        table(
            &[("Type", ""), ("Latest", "text-right"), ("Count", "text-right")],
            &["100%", "0%", "0%"],
            &rows,
        )
    };
    Ok(Card {
        id: "exceptions",
        name: "Exceptions".to_owned(),
        details: format!("past {}", period.for_humans()),
        cols: "6",
        rows: 1,
        actions: select(query, "exceptions", "Sort by", &options, &selected),
        body,
    }
    .render())
}

/// `Livewire\SlowRequests` and `Livewire\SlowOutgoingRequests`: method, route or URI, count and
/// slowest.
async fn requests_card(period: Period, query: &Query, outgoing: bool) -> laravel::Result<String> {
    let (id, name, kind, column, threshold_ms, thresholds, sample_rate) = if outgoing {
        let config = config::get::<SlowOutgoingRequestsConfig>();
        (
            "slow-outgoing-requests",
            "Slow Outgoing Requests",
            "slow_outgoing_request",
            "URI",
            config.threshold,
            Vec::new(),
            config.sample_rate,
        )
    } else {
        let config = config::get::<SlowRequestsConfig>();
        (
            "slow-requests",
            "Slow Requests",
            "slow_request",
            "Route",
            config.threshold,
            config.thresholds,
            config.sample_rate,
        )
    };
    let options = [("slowest", "slowest"), ("count", "count")];
    let (order_by, selected) = sort(query, id, &options);
    let rows = Pulse::aggregate(
        kind,
        &[Aggregate::Max, Aggregate::Count],
        period.interval(),
        Some(order_by),
        "desc",
        101,
    )
    .await?;
    let body = if rows.is_empty() {
        NO_RESULTS.to_owned()
    } else {
        let rows: Vec<Vec<(String, String)>> = rows
            .iter()
            .map(|row| {
                let key = decode_key(row.key.as_deref());
                let method = key.first().cloned().flatten().unwrap_or_default();
                let uri = key.get(1).cloned().flatten().unwrap_or_default();
                let action = key.get(2).cloned().flatten();
                let mut cell = format!(
                    r#"<code class="block text-xs text-gray-900 dark:text-gray-100 truncate" title="{0}">{0}</code>"#,
                    e(&uri)
                );
                if let Some(action) = action.filter(|action| !action.is_empty()) {
                    let _ = write!(
                        cell,
                        r#"<p class="mt-1 text-xs text-gray-500 dark:text-gray-400 truncate" title="{0}">{0}</p>"#,
                        e(&action)
                    );
                }
                if !thresholds.is_empty() {
                    let _ = write!(
                        cell,
                        r#"<p class="mt-1 text-xs text-gray-500 dark:text-gray-400">{}ms threshold</p>"#,
                        threshold(threshold_ms, &thresholds, &uri)
                    );
                }
                vec![
                    (TD.to_owned(), method_badge(&method)),
                    (format!("{TD} overflow-hidden max-w-[1px]"), cell),
                    (
                        format!("{TD_NUMERIC} text-gray-700 dark:text-gray-300 font-bold"),
                        count_cell(row.count.unwrap_or(0.0), sample_rate),
                    ),
                    (
                        format!("{TD_NUMERIC} text-gray-700 dark:text-gray-300"),
                        slowest_cell(row.max),
                    ),
                ]
            })
            .collect();
        table(
            &[
                ("Method", ""),
                (column, ""),
                ("Count", "text-right"),
                ("Slowest", "text-right"),
            ],
            &["0%", "100%", "0%", "0%"],
            &rows,
        )
    };
    Ok(Card {
        id,
        name: name.to_owned(),
        details: details(threshold_ms, &thresholds, period),
        cols: "6",
        rows: 1,
        actions: select(query, id, "Sort by", &options, &selected),
        body,
    }
    .render())
}

/// `Livewire\SlowJobs`.
async fn slow_jobs(period: Period, query: &Query) -> laravel::Result<String> {
    let config = config::get::<SlowJobsConfig>();
    let options = [("slowest", "slowest"), ("count", "count")];
    let (order_by, selected) = sort(query, "slow-jobs", &options);
    let rows = Pulse::aggregate(
        "slow_job",
        &[Aggregate::Max, Aggregate::Count],
        period.interval(),
        Some(order_by),
        "desc",
        101,
    )
    .await?;
    let body = if rows.is_empty() {
        NO_RESULTS.to_owned()
    } else {
        let rows: Vec<Vec<(String, String)>> = rows
            .iter()
            .map(|row| {
                let job = row.key.clone().unwrap_or_default();
                let mut cell = format!(
                    r#"<code class="block text-xs text-gray-900 dark:text-gray-100 truncate" title="{0}">{0}</code>"#,
                    e(&job)
                );
                if !config.thresholds.is_empty() {
                    let _ = write!(
                        cell,
                        r#"<p class="mt-1 text-xs text-gray-500 dark:text-gray-400">{}ms threshold</p>"#,
                        threshold(config.threshold, &config.thresholds, &job)
                    );
                }
                vec![
                    (format!("{TD} overflow-hidden max-w-[1px]"), cell),
                    (
                        format!("{TD_NUMERIC} text-gray-700 dark:text-gray-300 font-bold"),
                        count_cell(row.count.unwrap_or(0.0), config.sample_rate),
                    ),
                    (
                        format!("{TD_NUMERIC} text-gray-700 dark:text-gray-300"),
                        slowest_cell(row.max),
                    ),
                ]
            })
            .collect();
        table(
            &[("Job", ""), ("Count", "text-right"), ("Slowest", "text-right")],
            &["100%", "0%", "0%"],
            &rows,
        )
    };
    Ok(Card {
        id: "slow-jobs",
        name: "Slow Jobs".to_owned(),
        details: details(config.threshold, &config.thresholds, period),
        cols: "6",
        rows: 1,
        actions: select(query, "slow-jobs", "Sort by", &options, &selected),
        body,
    }
    .render())
}

fn period_selector(query: &Query, period: Period) -> String {
    let mut html = String::from(r#"<div class="flex">"#);
    for (value, label) in [
        ("1_hour", "1h"),
        ("6_hours", "6h"),
        ("24_hours", "24h"),
        ("7_days", "7d"),
    ] {
        let class = if value == period.value() {
            "text-gray-700 dark:text-gray-300"
        } else {
            "text-gray-300 dark:text-gray-600 hover:text-gray-400 dark:hover:text-gray-500"
        };
        let href = query.with("period", (value != "1_hour").then_some(value));
        let _ = write!(
            html,
            r#"<a href="{}" class="p-1 font-semibold sm:text-lg {class}">{label}</a>"#,
            e(&href)
        );
    }
    html.push_str("</div>");
    html
}

/// The whole dashboard page: `dashboard.blade.php` in `x-pulse`.
pub(crate) async fn render(query: &Query) -> laravel::Result<String> {
    let period = Period::parse(query.get("period"));
    let cards = [
        servers(period).await?,
        usage(period, query).await?,
        queues(period).await?,
        cache(period).await?,
        slow_queries(period, query).await?,
        exceptions(period, query).await?,
        requests_card(period, query, false).await?,
        slow_jobs(period, query).await?,
        requests_card(period, query, true).await?,
    ];
    // ` nonce="..."` on the page's `<style>` and `<script>` tags when the request has a CSP nonce.
    let nonce = laravel::view::csp_nonce()
        .map(|nonce| format!(" nonce=\"{}\"", e(&nonce)))
        .unwrap_or_default();
    Ok(include_str!("../resources/dashboard.html")
        .replace("__PULSE_NONCE__", &nonce)
        .replace(
            "__PULSE_CSS__",
            &format!("{}{}", include_str!("../resources/pulse.css"), queue_legend_css()),
        )
        .replace("__PULSE_PERIOD__", &period_selector(query, period))
        .replace("__PULSE_CARDS__", &cards.concat()))
}
