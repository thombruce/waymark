# Waymark

Todos that know where and when, built on [Sherwood](https://github.com/thombruce/sherwood) and served as HTML over HTTP and as a terminal UI over SSH: a list, a calendar, a grocery list, and a map you can scrub through time.

```sh
cargo run    # http://localhost:3000, ssh -p 2222 localhost
```

The list is at `/todos`: add, tick off, move up and down (or drag), delete. Every action is a plain form, so it works without JavaScript; with it, htmx swaps only what changed.

`$DATABASE_URL` picks the SQLite file (default `sqlite:waymark.db`), created and migrated on start. `$PORT`, `$SSH_PORT`, `$SSH_HOST_KEY` and `$RUST_LOG` are Sherwood's. There are no accounts yet, so anyone who can reach the server can edit the list: run it locally.
