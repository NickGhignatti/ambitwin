FROM rust-base AS chef
WORKDIR /app/backend/socket

# ── capture the dependency graph ────────────────────────────────────────
FROM chef AS planner
COPY schemas/claims-schema /app/schemas/claims-schema
COPY schemas/telemetry-schema /app/schemas/telemetry-schema
COPY schemas/notification-schema /app/schemas/notification-schema
COPY schemas/twin-schema /app/schemas/twin-schema
COPY backend/socket .
RUN cargo chef prepare --recipe-path recipe.json

# Debug-profile dependencies, shared by the `test` and `dev` stages below.
FROM chef AS debug-deps
COPY --from=planner /app/backend/socket/recipe.json recipe.json
COPY schemas/claims-schema /app/schemas/claims-schema
COPY schemas/telemetry-schema /app/schemas/telemetry-schema
COPY schemas/notification-schema /app/schemas/notification-schema
COPY schemas/twin-schema /app/schemas/twin-schema
RUN --mount=type=cache,target=/sccache,sharing=shared \
    RUSTC_WRAPPER=sccache SCCACHE_DIR=/sccache CARGO_INCREMENTAL=0 \
    cargo chef cook --recipe-path recipe.json

FROM debug-deps AS test
COPY backend/socket .

FROM debug-deps AS dev
COPY backend/socket .
# Built here, with the flags `cargo run` uses, so a container starts ready instead of compiling.
RUN cargo build
CMD ["cargo", "watch", "-x", "run"]

FROM chef AS builder
COPY --from=planner /app/backend/socket/recipe.json recipe.json
COPY schemas/claims-schema /app/schemas/claims-schema
COPY schemas/telemetry-schema /app/schemas/telemetry-schema
COPY schemas/notification-schema /app/schemas/notification-schema
COPY schemas/twin-schema /app/schemas/twin-schema
RUN cargo chef cook --release --target "$(uname -m)-unknown-linux-musl" --recipe-path recipe.json
COPY backend/socket .
# static musl binary: distroless/static ships no libc
RUN target="$(uname -m)-unknown-linux-musl" \
    && cargo build --release --target "$target" \
    && cp "target/$target/release/socket" /socket

FROM gcr.io/distroless/static-debian12:nonroot AS production
# no shell or package manager: `socket --health` probes itself
COPY --from=builder /socket /usr/local/bin/socket

EXPOSE 3000
CMD ["/usr/local/bin/socket"]
