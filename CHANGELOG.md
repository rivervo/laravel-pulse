# Changelog

All notable changes to this package are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/).

## Unreleased

- Dependencies: fancy-regex 0.22 (#9).

## 0.6.0 — 2026-12-30

- Requires laravel-rust 0.7 (`laravel-rust = "0.7"`). There is no release of this crate for laravel-rust 0.6; it moves straight from laravel-rust 0.5 to 0.7. Pulse uses none of the APIs 0.6 and 0.7 changed, so its code doesn't change. Its aggregate upserts are its own SQL statements (as in PHP), not laravel-rust's `upsert`, so 0.6's stricter MySQL/MariaDB upsert doesn't change them. Applications follow the [laravel-rust upgrade guide](https://github.com/laravel/rust-framework/blob/v0.7.0/docs/upgrade.md).
- Dependencies: tokio 1.55.1 (lockfile).

## 0.5.0 — 2026-12-24

- Requires laravel-rust 0.5 (`laravel-rust = "0.5"`). Pulse uses none of the APIs 0.5 changed, so its code doesn't change. Applications on laravel-rust 0.4 keep using 0.4.x. 0.5 adds none of the events the blocked recorders need (`CacheHit`, `CacheMissed`, the HTTP client's `ResponseReceived` and `ConnectionFailed`, `JobQueued`, `JobProcessing`), so they stay blocked. laravel-rust 0.5 retries a query once after a lost connection, but never inside a transaction: Pulse's aggregate upserts add to the stored values and all run in one transaction, so they can't count twice. Thanks @tpharaoh (#8). Applications follow the [laravel-rust upgrade guide](https://github.com/laravel/rust-framework/blob/v0.5.0/docs/upgrade.md).
- Dependencies: tokio 1.55.0, libc 0.2.192, thiserror 2.0.24, uuid 1.30.0 (lockfile).

## 0.4.0 — 2026-12-17

- Requires laravel-rust 0.4 (`laravel-rust = "0.4"`). Pulse uses none of the APIs 0.4 changed, so its code doesn't change. Thanks @MElkmeshi (#7). Applications follow the [laravel-rust upgrade guide](https://github.com/laravel/rust-framework/blob/v0.4.0/docs/upgrade.md).
- For applications whose users have ULID keys: laravel-rust 0.4 writes ULIDs in lowercase, so the user IDs Pulse records from now on (the `user_request` and `slow_user_request` keys) are lowercase while data recorded before the upgrade keeps the uppercase form. Until the old data is trimmed (`PULSE_STORAGE_KEEP`, at most 7 days), the Application Usage card can list the same user twice. The crate does not rewrite stored data.
- Dependencies: tokio 1.54.2, indexmap 2.15 (lockfile; Dependabot #5 and #6).

## 0.3.1 — 2026-12-10

- Updated `fancy-regex` to 0.21.

## 0.3.0 — 2026-12-09

- Requires laravel-rust 0.3 (`laravel-rust = "0.3"`; unified database API without sqlx, CSRF mismatches answered with 403). The storage, the migration and the tests use `laravel::db::{Connection, Transaction, Query}` and `laravel::db::AssertSqlSafe` instead of the removed `Any*` types and `laravel::db::sqlx`.
- The user resolver (`ResolvesUsers`) reads the request's `Auth` through its public `FromRequestParts` extractor, since laravel-rust 0.3 made `Auth::of` crate-private; the README's `gate` example does the same. `axum` 0.8 (already in laravel-rust's tree) is now a direct dependency.

## 0.2.0 — 2026-12-04

- Requires laravel-rust 0.2. Its `laravel::db::migrations!` macro is now declared at module level (`laravel::db::migrations!(fn migrations = "...");`), so applications on laravel-rust 0.1 stay on the previous release.
- fancy-regex 0.20 (#1), sha2 0.11 (#2) and sysinfo 0.40 (#3). With sysinfo 0.40, a server whose CPU, memory or disks it can't read reports zero usage and no disks instead of failing, and the server name falls back to `localhost` as before when the host name can't be read.

## 0.1.1 — 2026-12-02

- The dashboard's `<style>` and `<script>` tags and the Bunny Fonts stylesheet `<link>` carry the request's Content Security Policy nonce (`laravel::view::csp_nonce()`, which laravel-csp sets) as `nonce="..."`, so a nonce-based policy no longer blocks them. Without a nonce, they have no `nonce` attribute.
- No inline handlers or styles, which a nonce can't cover: the cards' sort selects lose `onchange="this.form.submit()"` (now `data-submit-on-change`, submitted by the page's script), and the Queues legend's `style="background:..."` becomes a `pulse-queue-{reading}` class in the page's stylesheet. The page looks and works the same.
- The `gate(..)` callback (`viewPulse`) is kept in the application's container instead of a process-wide `OnceLock`, so a second application in the same process (such as parallel tests) uses its own gate, not the first one's.

## 0.1.0 — 2026-12-02

First release.
