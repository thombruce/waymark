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

- `src/main.rs` — `connect()` opens SQLite (`$DATABASE_URL`, default `sqlite:waymark.db`, created if missing) and runs the embedded migrations (`migrations/`, rebuilt on change by `build.rs`); `site(pool)` makes `Site::with_state(&CONTENT, pool)` with the `/todos` routes, a nav entry, and `.htmx()`. No accounts yet: anyone who reaches the server can edit, so it's for running locally. Router tests drive `site().router()` with `oneshot` on an in-memory database, as plain form posts and as htmx fragment requests (`hx-request`).
- `src/todos.rs` — the list at `/todos`: add (`POST /todos`), done (`/todos/{id}/toggle`), delete, up/down (swap `position` with the neighbour in a transaction). Each action is a button in its own form, so it works without JS (post/redirect/get); with htmx (`Htmx::fragment()`), add and moves answer with the `section#todos` (the form and list), done with the `li`, delete with nothing (the `li` is swapped out). Buttons carry ids (`toggle-3`, `up-3`, …) so htmx keeps focus on the one pressed; the input autofocuses only after an add or a refusal. A blank or over-200-character title is a 422 with the form re-rendered.
- `content/` — the Markdown pages (`index.md` names the site).
