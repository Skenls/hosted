FROM node:24-bookworm-slim AS ui
WORKDIR /ui
COPY web/package*.json ./
RUN npm ci
COPY web/index.html web/settings.json web/releases.json web/vite.config.ts web/tsconfig.json ./
COPY web/src/ src/
COPY web/public/ public/
RUN npm run build

FROM rust:1.94-bookworm AS backend
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src/ src/
COPY web/settings.json web/releases.json web/
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/build/target cargo build --locked --release && cp target/release/hosted /hosted

FROM eclipse-temurin:21-jdk AS commands
WORKDIR /build
COPY commands/ commands/
RUN sh commands/build.sh

FROM docker:29-cli AS docker
FROM debian:bookworm-slim
WORKDIR /panel
COPY --from=docker /usr/local/bin/docker /usr/local/bin/docker
COPY --from=backend /hosted /panel/hosted
COPY --from=commands /build/target/grants.jar /panel/target/grants.jar
COPY --from=ui /ui/dist /panel/web/dist
ENV BIND=0.0.0.0:8080
EXPOSE 8080
CMD ["/panel/hosted"]
