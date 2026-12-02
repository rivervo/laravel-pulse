# Changelog

All notable changes to this package are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/).

## Unreleased

## 0.1.1 — 2026-12-02

- The dashboard's `<style>` and `<script>` tags and the Bunny Fonts stylesheet `<link>` carry the request's Content Security Policy nonce (`laravel::view::csp_nonce()`, which laravel-csp sets) as `nonce="..."`, so a nonce-based policy no longer blocks them. Without a nonce, they have no `nonce` attribute.
- No inline handlers or styles, which a nonce can't cover: the cards' sort selects lose `onchange="this.form.submit()"` (now `data-submit-on-change`, submitted by the page's script), and the Queues legend's `style="background:..."` becomes a `pulse-queue-{reading}` class in the page's stylesheet. The page looks and works the same.
- The `gate(..)` callback (`viewPulse`) is kept in the application's container instead of a process-wide `OnceLock`, so a second application in the same process (such as parallel tests) uses its own gate, not the first one's.

## 0.1.0 — 2026-12-02

First release.
