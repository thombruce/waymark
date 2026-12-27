# Waymark

Todos that know where and when, built on [Sherwood](https://github.com/thombruce/sherwood) and served as HTML over HTTP and as a terminal UI over SSH: a list, a calendar, a grocery list, and a map you can scrub through time.

```sh
cargo run    # http://localhost:3000, ssh -p 2222 localhost
```

`$PORT`, `$SSH_PORT`, `$SSH_HOST_KEY` and `$RUST_LOG` are Sherwood's.
