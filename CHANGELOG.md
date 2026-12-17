# Changelog

All notable changes to this package are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/).

## Unreleased

- Supports laravel-rust 0.4: the requirement is now `>=0.3, <1`. Applications on laravel-rust 0.3 keep working.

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
