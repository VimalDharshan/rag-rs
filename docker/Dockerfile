# Multi-stage build of the rag-rs binary. Build from the repository root:
#   docker build -f docker/Dockerfile -t rag-rs .
FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
# Fewer parallel jobs keep peak memory down on small Docker VMs; raise it if you have the RAM.
ARG CARGO_BUILD_JOBS=2
ENV CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS}
RUN cargo build --release --locked -p rag-rs

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates libstdc++6 \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --create-home --uid 10001 ragrs \
    && mkdir /data && chown ragrs /data
COPY --from=build /src/target/release/rag-rs /usr/local/bin/rag-rs
USER ragrs
ENV RAGRS_DATA_DIR=/data \
    RAGRS_API_KEYS_FILE=/data/api_keys.json \
    RAGRS_BIND_ADDR=0.0.0.0:8080
VOLUME /data
EXPOSE 8080
ENTRYPOINT ["rag-rs"]
CMD ["serve"]
