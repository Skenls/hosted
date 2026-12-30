FROM node:24-bookworm-slim AS ui
WORKDIR /ui
COPY web/package*.json ./
RUN npm ci
COPY web/index.html web/settings.json web/vite.config.ts web/tsconfig.json ./
COPY web/src/ src/
COPY web/public/ public/
RUN npm run build

FROM rust:1.94-bookworm AS backend
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src/ src/
COPY web/settings.json web/
RUN cargo build --locked --release

FROM docker:29-cli AS docker
FROM debian:bookworm-slim
WORKDIR /panel
COPY --from=docker /usr/local/bin/docker /usr/local/bin/docker
COPY --from=backend /build/target/release/hosted /panel/hosted
COPY --from=ui /ui/dist /panel/web/dist
ENV BIND=0.0.0.0:8080
EXPOSE 8080
CMD ["/panel/hosted"]
