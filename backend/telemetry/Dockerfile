FROM rust-base AS chef
WORKDIR /app/backend/telemetry

# ── capture the dependency graph ────────────────────────────────────────
FROM chef AS planner
COPY schemas/telemetry-schema /app/schemas/telemetry-schema
COPY schemas/claims-schema /app/schemas/claims-schema
COPY backend/libs/auth-policy-rust /app/backend/libs/auth-policy-rust
COPY schemas/twin-schema /app/schemas/twin-schema
COPY backend/telemetry .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS dev
COPY --from=planner /app/backend/telemetry/recipe.json recipe.json
COPY schemas/telemetry-schema /app/schemas/telemetry-schema
COPY schemas/claims-schema /app/schemas/claims-schema
COPY backend/libs/auth-policy-rust /app/backend/libs/auth-policy-rust
COPY backend/libs/auth-policy /app/backend/libs/auth-policy
COPY backend/libs/auth-contracts /app/backend/libs/auth-contracts
COPY schemas/twin-schema /app/schemas/twin-schema
RUN --mount=type=cache,target=/sccache,sharing=shared \
    RUSTC_WRAPPER=sccache SCCACHE_DIR=/sccache CARGO_INCREMENTAL=0 \
    cargo chef cook --recipe-path recipe.json
COPY schemas/fixtures /app/schemas/fixtures
COPY scripts/rust-integration-tests.sh /app/scripts/rust-integration-tests.sh
COPY backend/telemetry .
# Built here, with the flags `cargo run` uses, so a container starts ready instead of compiling.
RUN cargo build
CMD ["cargo", "watch", "-x", "run"]

FROM chef AS builder
COPY --from=planner /app/backend/telemetry/recipe.json recipe.json
COPY schemas/telemetry-schema /app/schemas/telemetry-schema
COPY schemas/claims-schema /app/schemas/claims-schema
COPY backend/libs/auth-policy-rust /app/backend/libs/auth-policy-rust
COPY backend/libs/auth-policy /app/backend/libs/auth-policy
COPY backend/libs/auth-contracts /app/backend/libs/auth-contracts
COPY schemas/twin-schema /app/schemas/twin-schema
RUN cargo chef cook --release --recipe-path recipe.json
COPY backend/telemetry .
RUN cargo build --release

FROM gcr.io/distroless/cc-debian12:nonroot AS production
# distroless: patched upstream, no shell or probe binary, so the healthcheck is `telemetry --health`
# ca-certificates and libssl ship in the base image; zlib does not
COPY --from=builder /usr/lib/x86_64-linux-gnu/libz.so.1 /usr/lib/x86_64-linux-gnu/libz.so.1
COPY --from=builder /app/backend/telemetry/target/release/telemetry /usr/local/bin/telemetry

EXPOSE 3000
CMD ["/usr/local/bin/telemetry"]
