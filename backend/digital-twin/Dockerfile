FROM rust-base AS chef
WORKDIR /app/backend/digital-twin
COPY schemas/claims-schema /app/schemas/claims-schema
COPY backend/libs/auth-policy-rust /app/backend/libs/auth-policy-rust
COPY backend/libs/auth-policy /app/backend/libs/auth-policy
COPY backend/libs/auth-contracts /app/backend/libs/auth-contracts
COPY schemas/twin-schema /app/schemas/twin-schema
COPY schemas/telemetry-schema /app/schemas/telemetry-schema

# ── capture the dependency graph ────────────────────────────────────────
FROM chef AS planner
COPY backend/digital-twin .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS dev
COPY --from=planner /app/backend/digital-twin/recipe.json recipe.json
RUN --mount=type=cache,target=/sccache,sharing=shared \
    RUSTC_WRAPPER=sccache SCCACHE_DIR=/sccache CARGO_INCREMENTAL=0 \
    cargo chef cook --recipe-path recipe.json
COPY schemas/fixtures /app/schemas/fixtures
COPY schemas/json /app/schemas/json
COPY scripts/rust-integration-tests.sh /app/scripts/rust-integration-tests.sh
COPY backend/digital-twin .
# Built here, with the flags `cargo run` uses, so a container starts ready instead of compiling.
RUN cargo build
CMD ["cargo", "watch", "-x", "run"]

FROM chef AS builder
COPY --from=planner /app/backend/digital-twin/recipe.json recipe.json
RUN cargo chef cook --release --target "$(uname -m)-unknown-linux-musl" --recipe-path recipe.json
COPY backend/digital-twin .
# static musl binary: distroless/static ships no libc
RUN target="$(uname -m)-unknown-linux-musl" \
    && cargo build --release --target "$target" \
    && cp "target/$target/release/digital-twin" /digital-twin

FROM gcr.io/distroless/static-debian12:nonroot AS production
# distroless: no shell or package manager, patched upstream, so no apt-get upgrade step
COPY --from=builder /digital-twin /usr/local/bin/digital-twin

EXPOSE 3000
CMD ["/usr/local/bin/digital-twin"]
