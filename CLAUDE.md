# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Overview

Waymark: a todo app on Sherwood (`../sherwood`) whose todos know where and when ("Pick up milk at the grocery store"). Views planned: list, calendar, groceries, and a map with a time scrubber (like `../../inkpot`'s Map). The first app built on Sherwood 0.11's interactivity: htmx boost site-wide (`Site::htmx()`), fragments for done/add/delete/reorder via the `Htmx` extractor, plain forms underneath so everything works without JS. Over SSH: the same lists as screens and keys.

Its plan lives outside any repo, in `../plans/waymark.md` (private); engine needs it surfaces go in `../sherwood/ROADMAP.md`.

## Commands

- `cargo run` / `cargo test` / `cargo fmt` / `cargo clippy --all-targets`
- Strict clippy as in the other Sherwood repos: panic-prone patterns denied, `pedantic`/`nursery` warn. Tests use `Result` and `#[allow(clippy::panic_in_result_fn)]`.

## Working on the engine alongside

The gitignored `.cargo/config.toml` patches `sherwood` and `drizzle-css` to the sibling checkouts; see `../CLAUDE.md` for the lockfile gotchas (never commit a path-sourced `Cargo.lock`).

## Architecture

- `src/main.rs` — embeds `content/` and builds the `Site` (`site()`, shared with the tests), with `.htmx()`.
- `content/` — the Markdown pages (`index.md` names the site).
