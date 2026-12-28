FROM rust:1-bookworm AS builder

WORKDIR /app

# Cache dependency compilation separately from application source edits.
COPY Cargo.toml Cargo.lock ./
RUN mkdir -p src \
    && printf 'fn main() {}\n' > src/main.rs \
    && RUSTFLAGS="-Awarnings" cargo build --release --locked \
    && rm -rf src

COPY src ./src

RUN touch src/main.rs \
    && cargo build --release --locked --bin resend-smtp-bridge \
    && strip /app/target/release/resend-smtp-bridge

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system kinet \
    && useradd --system --gid kinet --no-create-home kinet

WORKDIR /app

COPY --from=builder /app/target/release/resend-smtp-bridge /usr/local/bin/resend-smtp-bridge

USER kinet

EXPOSE 2525

CMD ["/usr/local/bin/resend-smtp-bridge"]
