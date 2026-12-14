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
# `laravel::embed!` compiles dist/ into the binary, and build.rs stops a release build whose dist/ has no shell.
RUN touch src/main.rs src/lib.rs \
    && cargo build --release --locked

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
# mimalloc reads its options before `main` runs, so they're set here: no transparent huge pages, which keep memory a
# poll freed resident, and no arena reserved up front. The parse children run without huge pages whenever the server
# does, since mimalloc turns that setting into a prctl the kernel keeps across exec.
ENV APP_NAME=offprint \
    APP_ENV=production \
    APP_DEBUG=false \
    SERVER_HOST=0.0.0.0 \
    SESSION_DRIVER=database \
    CACHE_STORE=database \
    MIMALLOC_ALLOW_THP=0 \
    MIMALLOC_ARENA_RESERVE=0
EXPOSE 8000
CMD ["/app/offprint"]
