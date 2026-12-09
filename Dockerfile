# syntax=docker/dockerfile:1
ARG RUST_IMAGE=rust:1.100.1-bookworm@sha256:e8e9a26557403bec5a37ba8b0c3f57ec0992f984ade7dee820071ab418a86b85
ARG NODE_IMAGE=node:24-bookworm-slim@sha256:115c0283a4266dd3efe6c0cd3841738842d8fd66fb8b4fd2eebbaee2ff7d27b8
ARG RUNTIME_IMAGE=debian:bookworm-slim@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e

FROM ${RUST_IMAGE} AS rust-build
RUN apt-get update && apt-get install -y --no-install-recommends cmake libssl-dev && rm -rf /var/lib/apt/lists/*
WORKDIR /build
COPY Cargo.toml Cargo.lock build.rs ./
COPY src ./src
COPY migrations ./migrations
COPY schemas ./schemas
COPY packs ./packs
COPY contracts ./contracts
COPY fixtures ./fixtures
ARG ULPF_BUILD_ID=local
ENV ULPF_BUILD_ID=${ULPF_BUILD_ID}
ENV CARGO_TARGET_DIR=/build-target
ENV CARGO_BUILD_JOBS=5
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/build-target \
    cargo build --locked --release && cp /build-target/release/ulpf /ulpf

FROM ${NODE_IMAGE} AS web-build
WORKDIR /build
COPY web/package*.json ./
RUN --mount=type=cache,target=/root/.npm npm ci
COPY web ./
RUN npm run build

FROM ${RUNTIME_IMAGE} AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libssl3 iproute2 iptables && rm -rf /var/lib/apt/lists/* \
    && useradd --no-create-home --uid 10001 ulpf && install -d -o ulpf -g ulpf /data /app
COPY --from=rust-build /ulpf /usr/local/bin/ulpf
COPY --from=web-build /build/dist /app/web
COPY fixtures /app/fixtures
COPY --chmod=755 deploy/block-egress.sh /usr/local/bin/ulpf-block-egress
USER ulpf
WORKDIR /app
ENV ULPF_WEB_DIR=/app/web ULPF_BLOB_DIR=/data
ENTRYPOINT ["ulpf"]
