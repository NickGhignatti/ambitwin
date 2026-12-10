FROM rust-base AS chef
WORKDIR /app/backend/notification

# ── capture the dependency graph ────────────────────────────────────────
FROM chef AS planner
COPY schemas/claims-schema /app/schemas/claims-schema
COPY schemas/telemetry-schema /app/schemas/telemetry-schema
COPY schemas/notification-schema /app/schemas/notification-schema
COPY backend/notification .
RUN cargo chef prepare --recipe-path recipe.json

# Debug-profile dependencies, shared by the `test` and `dev` stages below.
FROM chef AS debug-deps
COPY --from=planner /app/backend/notification/recipe.json recipe.json
COPY schemas/claims-schema /app/schemas/claims-schema
COPY schemas/telemetry-schema /app/schemas/telemetry-schema
COPY schemas/notification-schema /app/schemas/notification-schema
RUN --mount=type=cache,target=/sccache,sharing=shared \
    RUSTC_WRAPPER=sccache SCCACHE_DIR=/sccache CARGO_INCREMENTAL=0 \
    cargo chef cook --recipe-path recipe.json

FROM debug-deps AS test
COPY backend/notification .

FROM debug-deps AS dev
COPY backend/notification .
# Built here, with the flags `cargo run` uses, so a container starts ready instead of compiling.
RUN cargo build
CMD ["cargo", "watch", "-x", "run"]

FROM chef AS builder
COPY --from=planner /app/backend/notification/recipe.json recipe.json
COPY schemas/claims-schema /app/schemas/claims-schema
COPY schemas/telemetry-schema /app/schemas/telemetry-schema
COPY schemas/notification-schema /app/schemas/notification-schema
RUN cargo chef cook --release --target "$(uname -m)-unknown-linux-musl" --recipe-path recipe.json
COPY backend/notification .
# static musl binary: distroless/static ships no libc
RUN target="$(uname -m)-unknown-linux-musl" \
    && cargo build --release --target "$target" \
    && cp "target/$target/release/notification" /notification

FROM gcr.io/distroless/static-debian12:nonroot AS production
# distroless: no shell or package manager, patched upstream, so no apt-get upgrade step
COPY --from=builder /notification /usr/local/bin/notification

EXPOSE 3000
CMD ["/usr/local/bin/notification"]
