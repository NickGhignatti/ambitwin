FROM rust-base AS chef
WORKDIR /app/backend/chat

# ── capture the dependency graph ────────────────────────────────────────
FROM chef AS planner
COPY schemas/claims-schema /app/schemas/claims-schema
COPY backend/chat .
RUN cargo chef prepare --recipe-path recipe.json

# Debug-profile dependencies, shared by the `test` and `dev` stages below.
FROM chef AS debug-deps
COPY --from=planner /app/backend/chat/recipe.json recipe.json
COPY schemas/claims-schema /app/schemas/claims-schema
RUN --mount=type=cache,target=/sccache,sharing=shared \
    RUSTC_WRAPPER=sccache SCCACHE_DIR=/sccache CARGO_INCREMENTAL=0 \
    cargo chef cook --recipe-path recipe.json

FROM debug-deps AS test
COPY backend/chat .

FROM debug-deps AS dev
COPY backend/chat .
# Built here, with the flags `cargo run` uses, so a container starts ready instead of compiling.
RUN cargo build
CMD ["cargo", "watch", "-x", "run"]

FROM chef AS builder
COPY --from=planner /app/backend/chat/recipe.json recipe.json
COPY schemas/claims-schema /app/schemas/claims-schema
RUN cargo chef cook --release --target "$(uname -m)-unknown-linux-musl" --recipe-path recipe.json
COPY backend/chat .
# static musl binary: distroless/static ships no libc
RUN target="$(uname -m)-unknown-linux-musl" \
    && cargo build --release --target "$target" \
    && cp "target/$target/release/chat" /chat

FROM gcr.io/distroless/static-debian12:nonroot AS production
# distroless: no shell or package manager, patched upstream, so no apt-get upgrade step
COPY --from=builder /chat /usr/local/bin/chat

EXPOSE 3000
CMD ["/usr/local/bin/chat"]
