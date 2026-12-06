FROM rust:1-bookworm AS builder

WORKDIR /app

# Cache dependency compilation separately from application source edits.
# Cargo.lock is optional because it is git-ignored in development checkouts.
COPY Cargo.toml Cargo.lock* ./
RUN mkdir -p src \
    && printf 'fn main() {}\n' > src/main.rs \
    && RUSTFLAGS="-Awarnings" cargo build --release \
    && rm -rf src

COPY assets ./assets
COPY migrations ./migrations
COPY src ./src

RUN touch src/main.rs \
    && cargo build --release --bin kinet-api \
    && strip /app/target/release/kinet-api

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system kinet \
    && useradd --system --gid kinet --no-create-home kinet

WORKDIR /app

COPY --from=builder /app/target/release/kinet-api /usr/local/bin/kinet-api
COPY --from=builder /app/migrations /app/migrations

RUN chown -R kinet:kinet /app

USER kinet

EXPOSE 8080

CMD ["/usr/local/bin/kinet-api"]
