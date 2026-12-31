# Waymark

Todos that know where and when, built on [Sherwood](https://github.com/thombruce/sherwood) and served as HTML over HTTP and as a terminal UI over SSH: a list, a calendar, events (birthdays, Christmas, a trip: places in time), a grocery list, a board of what's to do, in progress and done, and a map you can scrub through time.

```sh
export DATABASE_URL=postgres://…/waymark    # any Postgres 15 or later you can reach
cargo install sqlx-cli --no-default-features --features postgres,rustls
sqlx migrate run        # before the first build, and after adding a migration
printf '%s' "$pw" | cargo run -- add-user ada   # an account: sign-up is closed
cargo run               # http://localhost:3000, ssh -p 2222 localhost
cargo test              # on the same server, in a waymark_test database
```

Queries are checked against the database's schema as they compile (sqlx's `query!`), so building needs it running and migrated.

The list is at `/todos`, a checklist: add (with a due date, if you like), tick off, edit (the pencil), move up and down (or drag), delete. Titles you've used before are suggested as you type. Tag a todo by typing `+ski-trip` in its title (or on its edit page); each tag has a page listing its todos. Save views at `/views`: a filter (tags, any of; due today or overdue, within a week, or undated) and whether done todos sink or hide, each a checklist page. A todo can repeat, every so often from its date or so long after it's done; ticking it brings the next one (with its sub-tasks), and the done ones are kept as its history. A todo can have sub-tasks ("Pick up groceries": milk, bread, eggs), one level deep, shown under it with "2 of 3 done"; they take its date and place unless given their own. Overdue todos say so. Todos can be at named places (`/places`: Home, Tesco Kendal), picked on a todo's edit page. A place can be kinds of place (a supermarket, a bakery), and a todo can be at a kind ("any supermarket") instead of one place: it shows at every place of that kind, on the map and on each place's page, whose "Everything here" checklist is your shopping list there. A place's address is located with OpenStreetMap's [Nominatim](https://nominatim.org/) when saved (so the address is sent to the OpenStreetMap Foundation; leave it out to keep a place private): set `WAYMARK_CONTACT` to an email or URL for its User-Agent, or `WAYMARK_GEOCODER_URL` to use another Nominatim-compatible service. The calendar at `/calendar` shows a month of them by due date (a grid on a wide screen, an agenda on a phone). The map at `/map` shows a day's todos by place, with a slider to scrub through the days ([Leaflet](https://leafletjs.com), BSD-2-Clause; map tiles from OpenStreetMap, so your browser asks them for the area you're looking at); without JavaScript it's a list. Icons are [Lucide](https://lucide.dev)'s (ISC). Every action is a plain form, so it works without JavaScript; with it, htmx swaps only what changed.

The board is at `/board`: the list's todos as cards in To do, In progress and Done. Drag a card between columns, or use its buttons; moving one into Done ticks it off.

Over SSH (`ssh -p 2222 localhost`), `t` opens the same list, each todo with its number (`#17`): `a` adds, and `d`, `w`, `x`, `k` and `j` tick off (or un-tick), set or clear the date of, delete, or move up and down the todo whose number you type (`w 17 2026-12-30`). Numbers are ids, never reused, so a screen left open never acts on a different todo than the one shown (one that's gone is refused); `r` refreshes it.

`$DATABASE_URL` names the Postgres database, migrated on start: a local install, or a hosted one. `$PORT`, `$SSH_PORT`, `$SSH_HOST_KEY` and `$RUST_LOG` are Sherwood's. Waymark's pages need an account (`add-user`, above; `set-password` changes a password and signs that account out everywhere), and each account's todos, places, tags and views are its own. Over SSH, link your key first: signed in on the web, get a code at `/keys` ("SSH keys" in the nav), then `ssh` with the key, press `l` and type the code. That key then opens your own list, calendar and map; without a linked key they ask you to sign in (the content pages still show). Accounts are Sherwood's (`sherwood::accounts`); linking keys isn't for a live site yet (thombruce/sherwood#59).
