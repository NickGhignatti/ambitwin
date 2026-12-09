FROM rust-base AS chef
WORKDIR /app/backend/dashboard
COPY schemas/telemetry-schema /app/schemas/telemetry-schema
COPY schemas/claims-schema /app/schemas/claims-schema
COPY backend/libs/auth-policy /app/backend/libs/auth-policy
COPY backend/libs/auth-policy-rust /app/backend/libs/auth-policy-rust
COPY backend/libs/auth-contracts /app/backend/libs/auth-contracts

FROM chef AS planner
COPY backend/dashboard .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS dev
COPY --from=planner /app/backend/dashboard/recipe.json recipe.json
RUN --mount=type=cache,target=/sccache,sharing=shared \
    RUSTC_WRAPPER=sccache SCCACHE_DIR=/sccache CARGO_INCREMENTAL=0 \
    cargo chef cook --recipe-path recipe.json
COPY backend/dashboard .
# Built here, with the flags `cargo run` uses, so a container starts ready instead of compiling.
RUN cargo build
CMD ["cargo", "watch", "-x", "run"]

FROM chef AS builder
COPY --from=planner /app/backend/dashboard/recipe.json recipe.json
RUN cargo chef cook --release --target "$(uname -m)-unknown-linux-musl" --recipe-path recipe.json
COPY backend/dashboard .
# static musl binary: distroless/static ships no libc
RUN target="$(uname -m)-unknown-linux-musl" \
    && cargo build --release --target "$target" \
    && cp "target/$target/release/dashboard" /dashboard

FROM gcr.io/distroless/static-debian12:nonroot AS production
# distroless: no shell or package manager, patched upstream, so no apt-get upgrade step
COPY --from=builder /dashboard /usr/local/bin/dashboard

EXPOSE 3000
CMD ["/usr/local/bin/dashboard"]
