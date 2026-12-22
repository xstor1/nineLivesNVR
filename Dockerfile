FROM node:22-trixie-slim AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
RUN npm run build && mkdir /licences \
 && cp node_modules/hls.js/LICENSE /licences/hls.js.txt \
 && cp node_modules/svelte/LICENSE.md /licences/svelte.md \
 && cp node_modules/@fontsource-variable/host-grotesk/LICENSE /licences/host-grotesk.txt

FROM rust:1.100-trixie AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/src/target \
    cargo build --release --locked -p nvr && cp target/release/nvr /

FROM debian:trixie-slim
COPY --from=build /nvr /usr/local/bin/nvr
COPY --from=web /web/dist /usr/share/nvr/web
COPY LICENSE THIRD_PARTY.md /usr/share/doc/nvr/
COPY --from=web /licences /usr/share/doc/nvr/licences
# A new volume takes over these rights, whichever user the containers run as.
RUN mkdir -m 1777 /go2rtc
USER 1000:1000
ENTRYPOINT ["nvr"]
