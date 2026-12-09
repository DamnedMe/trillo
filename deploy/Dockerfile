# trillo-server: built on the server itself, so it works on ARM (Oracle Ampere) and x86.
FROM rust:1-slim-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p trillo-server

FROM debian:bookworm-slim
RUN useradd --system --no-create-home trillo
COPY --from=build /src/target/release/trillo-server /usr/local/bin/trillo-server
USER trillo
ENV TRILLO_BIND=0.0.0.0:8080
EXPOSE 8080
CMD ["trillo-server"]
