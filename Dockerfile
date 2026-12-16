FROM node:24-trixie-slim AS reader
WORKDIR /src
COPY package.json package-lock.json ./
RUN npm ci
COPY index.html tsconfig.json vite.config.ts ./
COPY public ./public
COPY resources ./resources
RUN npm run build

FROM rust:1.100-slim-trixie AS server
WORKDIR /src
# Compile the dependencies against stub sources first, so a change to the application alone reuses this layer.
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo 'fn main() {}' > src/main.rs && touch src/lib.rs \
    && cargo build --release --locked
COPY build.rs ./
COPY database ./database
COPY src ./src
COPY --from=reader /src/dist ./dist
# `laravel::embed!` compiles dist/ into the binary. The binary is left execute-only, so Linux starts each
# offprint process non-dumpable rather than only from `main()` on: see Security in the README.
RUN touch src/main.rs src/lib.rs \
    && cargo build --release --locked \
    && chmod 0111 target/release/offprint

FROM debian:trixie-slim
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
RUN groupadd --system --gid 10001 offprint \
    && useradd --system --uid 10001 --gid offprint --no-create-home --shell /usr/sbin/nologin offprint
WORKDIR /app
COPY --from=server /src/target/release/offprint /app/offprint
USER 10001:10001
# The container's network is the boundary: publish the port on 127.0.0.1 locally, or put a platform's proxy in front.
ENV APP_NAME=offprint \
    SERVER_HOST=0.0.0.0 \
    SESSION_DRIVER=database \
    CACHE_STORE=database
EXPOSE 8000
CMD ["/app/offprint"]
