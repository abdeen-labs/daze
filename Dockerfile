# The alert server, and nothing else of this repository. docs/server.md says how to run it.

FROM rust:1-slim-trixie AS build
WORKDIR /src
# Not rust-toolchain.toml, which asks for Apple's targets.
COPY Cargo.toml Cargo.lock ./
COPY crates crates
RUN cargo build --release --locked --package daze-server

FROM debian:trixie-slim
# The certificates are for connecting to Apple.
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --no-create-home --shell /usr/sbin/nologin daze
COPY --from=build /src/target/release/daze-server /usr/local/bin/daze-server
USER daze
EXPOSE 8080
# Without a shell in between, so that the signal to stop reaches the server.
CMD ["daze-server"]
