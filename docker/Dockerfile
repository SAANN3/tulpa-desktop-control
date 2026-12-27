# grim 1.5 supports capturing a single window by its foreign toplevel handle.
FROM debian:testing-slim AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends \
    grim wtype tesseract-ocr tesseract-ocr-eng tesseract-ocr-rus python3-gi gir1.2-atspi-2.0 \
    && grim -h 2>&1 | grep -q ' -T ' \
    && rm -rf /var/lib/apt/lists/*

FROM runtime AS builder
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates cargo gcc libc6-dev libwayland-dev pkg-config wayland-protocols \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /build
# Resolve the host alone so building the desktop image never fetches the Tulpa SDK.
COPY Cargo.lock ./
COPY crates/host/ ./
# build.rs writes helpers outside Cargo's target cache. Rebuild the local
# crate with each source layer, keeping only dependency artifacts warm.
RUN --mount=type=cache,target=/root/.cargo/registry,sharing=locked --mount=type=cache,target=/build/target,sharing=locked \
    cargo clean --release -p computer-host \
    && cargo build --release --jobs 2 --bin computer-host \
    && install -D target/release/computer-host /out/computer-host \
    && install -D -t /out/helpers helpers/window helpers/pointer helpers/keys helpers/atspi_tree.py

FROM runtime
COPY --from=builder /out/ /usr/local/bin/
ENV LANG=C.UTF-8 XDG_RUNTIME_DIR=/run/desktop
USER 65534:65534
ENTRYPOINT ["/usr/local/bin/computer-host"]
CMD ["run"]
