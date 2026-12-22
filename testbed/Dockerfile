# One image for the whole test environment: cameras, recorders and runner.
FROM rust:1.100-trixie AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/src/target \
    cargo build --release --locked -p testkit -p nvr \
    && cp target/release/testkit target/release/nvr /

FROM bluenviron/mediamtx:1.23.0 AS mediamtx

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
      ca-certificates curl docker-cli ffmpeg iproute2 libfaketime procps \
    && rm -rf /var/lib/apt/lists/* \
    && ln -s "$(find /usr/lib -name libfaketime.so.1)" /usr/local/lib/libfaketime.so.1
COPY --from=mediamtx /mediamtx /usr/local/bin/mediamtx
COPY --from=build /testkit /nvr /usr/local/bin/
COPY testbed/ /testbed/
