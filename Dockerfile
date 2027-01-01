# ---- build ----
# Builder and runtime must share a glibc: pin both to bookworm.
FROM rust:1-slim-bookworm AS builder
WORKDIR /app
COPY Cargo.toml Cargo.lock build.rs ./
COPY src ./src
COPY content ./content
COPY assets ./assets
COPY migrations ./migrations
# The queries' cache (`cargo sqlx prepare`): there's no database to check
# them against here.
COPY .sqlx ./.sqlx
ENV SQLX_OFFLINE=true
RUN cargo build --release --locked

# ---- runtime ----
FROM debian:bookworm-slim
# ponytail: no cargo-chef dep-caching layer; add when compile time bites.
# CA certificates for the geocoder (reqwest loads the system's; without
# them locating places is off).
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=builder /app/target/release/waymark /usr/local/bin/waymark
# Non-root; SSH binds 2222 (unprivileged), so no root needed.
USER 1000:1000
CMD ["waymark"]
