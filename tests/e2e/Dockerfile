FROM rust:1.96.1-bookworm@sha256:a339861ae23e9abb272cea45dfafde21760d2ce6577a70f8a926153677902663 AS wasm
RUN rustup target add wasm32-wasip2
# MultiRelay's secp256k1-sys builds a C library for WASI.
ARG TARGETARCH
RUN case "$TARGETARCH" in \
      amd64) arch=x86_64; sha=b7d4d944c88503e4f21d84af07ac293e3440b1b6210bfd7fe78e0afd92c23bc2 ;; \
      arm64) arch=arm64; sha=4cf4c553c4640e63e780442146f87d83fdff5737f988c06a6e3b2f0228e37665 ;; \
      *) exit 1 ;; \
    esac && \
    curl -fsSL --retry 3 "https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-27/wasi-sdk-27.0-$arch-linux.tar.gz" -o /tmp/wasi.tar.gz && \
    echo "$sha  /tmp/wasi.tar.gz" | sha256sum -c && \
    mkdir /wasi && tar -xzf /tmp/wasi.tar.gz --strip-components=1 -C /wasi
ENV CC_wasm32_wasip2=/wasi/bin/clang AR_wasm32_wasip2=/wasi/bin/llvm-ar
WORKDIR /multirelay
COPY --from=relay-src Cargo.toml Cargo.lock config.json LICENSE openapi.json ./
COPY --from=relay-src dev/package.py dev/
COPY --from=relay-src src src
COPY --from=relay-src wasm wasm
COPY --from=relay-src storage storage
COPY --from=relay-src static static
COPY --from=relay-src ui ui
COPY --from=relay-src Makefile .
RUN --mount=type=cache,target=/usr/local/cargo/registry make package
WORKDIR /marketstalls
COPY --from=stalls-src Makefile Cargo.toml Cargo.lock config.json LICENSE* ./
COPY --from=stalls-src dev/package.py dev/
COPY --from=stalls-src src src
COPY --from=stalls-src wasm wasm
COPY --from=stalls-src storage storage
COPY --from=stalls-src static static
COPY --from=stalls-src ui ui
RUN --mount=type=cache,target=/usr/local/cargo/registry make package

FROM ghcr.io/astral-sh/uv:0.11.0@sha256:e49fde5daf002023f0a2e2643861ce9ca8a8da5b73d0e6db83ef82ff99969baf AS uv
FROM python:3.12.12-bookworm@sha256:c0abd0758831ad99b7a29e0c1a875da9c4abb9a2e3f21e2eeb585dbcadfb6cd0 AS lnbits
WORKDIR /app
COPY --from=uv /uv /usr/local/bin/
COPY --from=core-src pyproject.toml uv.lock README.md ./
RUN --mount=type=cache,target=/root/.cache/uv uv sync --frozen --no-dev --no-install-project
COPY --from=core-src lnbits lnbits
RUN --mount=type=cache,target=/root/.cache/uv uv sync --frozen --no-dev
COPY --from=wasm /multirelay/dist/*.zip /marketstalls/dist/*.zip /packages/
COPY server.py .
CMD [".venv/bin/python", "server.py"]

FROM node:18.20.8-bookworm-slim@sha256:f9ab18e354e6855ae56ef2b290dd225c1e51a564f87584b9bd21dd651838830e AS client
WORKDIR /app
COPY --from=client-src package.json package-lock.json .npmrc ./
RUN npm ci --no-audit --no-fund
COPY --from=client-src .eslintrc.cjs .eslintignore index.html jsconfig.json postcss.config.cjs quasar.config.js ./
COPY --from=client-src public public
COPY --from=client-src src src
RUN npm run build

FROM nginx:1.29.4-alpine@sha256:4870c12cd2ca986de501a804b4f506ad3875a0b1874940ba0a2c7f763f1855b2 AS market
COPY --from=client /app/market /usr/share/nginx/html
COPY nginx.conf /etc/nginx/conf.d/default.conf
COPY setup.html /usr/share/nginx/html/

FROM mcr.microsoft.com/playwright:v1.62.1-noble@sha256:dcc5531e97840b9b5e794f2814476b21571c5124a3fca2267d73041f56e7580e AS runner
WORKDIR /suite
COPY --from=core-npm package.json package-lock.json ./
RUN npm ci --ignore-scripts --no-audit --no-fund
COPY *.mjs ./
CMD ["node", "suite.mjs"]
