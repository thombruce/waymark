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
- `src/todos.rs` — the list at `/todos`: add (`POST /todos`), done (`/todos/{id}/toggle`), delete, up/down (swap `position` with the neighbour in a `BEGIN IMMEDIATE` transaction, so overlapping writes wait rather than fail). Each action is a button in its own form, so it works without JS (post/redirect/get); with htmx (`Htmx::fragment()`), add, moves and delete answer with the `section#todos` (the form and list), done with the `li`. Buttons carry ids (`toggle-3`, `up-3`, …) so htmx keeps focus on the one pressed; the input autofocuses only after an add, a delete (the button pressed is gone) or a refusal. A blank or over-200-character title is a 422 with the form re-rendered (`aria-describedby` to the error). A database failure answers htmx where the message fits (`fragment_error`): an `li role="alert"` for an item, else `HX-Retarget: #todo-status` (a status line outside the list) so the list and a typed draft survive. CI runs `--locked`, so a path-sourced `Cargo.lock` fails it.
- `src/terminal.rs` — the list over SSH, in Sherwood's default layout: `Site::screen("/todos")` renders it numbered (`text`), and `Site::action`s on that screen are its writes, by id (`#17`, shown on the screen): `a` add (the title), `d` done/undo, `x` delete, `k`/`j` up/down. Ids, not places in the list: the screen can be stale (it reloads on `r` or after an action), and a place could then pick another todo; ids are `AUTOINCREMENT` (migration 0002) so a deleted todo's id is never reused. Moves past either end are refused (`swap_with_neighbour` reports whether it moved). `pick` checks the id exists; a bad one is `Outcome::Rejected` with a reason (the prompt stays open). `validate` turns runs of whitespace (pasted tabs, newlines) into single spaces and refuses other control characters (escapes), for both frontends. The writes are `todos.rs`'s `insert`, `toggle_done`, `remove` and `swap_with_neighbour`, shared with the web handlers. Tested by calling them directly, since a `ScreenContext` can't be built outside Sherwood.
- Dragging: `POST /todos/order` (`order=3,1,2`) renumbers the whole list in one `BEGIN IMMEDIATE` transaction: the ids given first, then any the page didn't list (added elsewhere), ignoring unknown and repeated ids. `assets/todos.js` (a module, served by `Site::assets`) sets up SortableJS on each `ul[data-sortable]`, idempotently (a `WeakMap` of setup promises, so handles show only once drag works, and stay hidden if the library fails to load), for whatever `htmx.onLoad` sees (the page, a list swapped in, or a single item swapped in after a tick, whose handle it shows) and once at the top level, since arriving by a boosted link the module can run after htmx's load event; a list htmx swaps out is destroyed (`htmx:beforeCleanupElement`), as Sortable otherwise keeps it; the library's fingerprinted URL is the list's `data-sortable`, loaded with `import()` (once per page). The drag handles render `hidden` and the script shows them, since they need it. `assets/vendor/` holds SortableJS 1.15.7's ESM build (MIT, `LICENSE-sortablejs.txt`); update with `npm pack sortablejs@<v>`, checking the integrity.
- `assets/` — scripts served under `/assets/` (`Site::assets`), linked with `content.asset_href`.
- `content/` — the Markdown pages (`index.md` names the site).
