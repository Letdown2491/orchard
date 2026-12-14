#!/usr/bin/env bash
# Builds Orchard inside a container (the host is atomic: no toolchain).
# Builds localhost/orchard-dev-rust from the containerfile on first
# use; rustup and the cargo registry live in named volumes so later
# builds are incremental.
#
#   ./scripts/build.sh check
#   ./scripts/build.sh test --workspace
#   ./scripts/build.sh build --release
#   ./scripts/build.sh exec <command>   # any command in the container
set -euo pipefail
cd "$(dirname "$0")/.."

IMAGE=localhost/orchard-dev-rust

if ! podman image exists "$IMAGE"; then
  podman build -t "$IMAGE" -f containers/orchard-dev-rust.containerfile containers/
fi

podman run --rm \
  -v "$PWD":/work:Z -w /work \
  -v orchard-cargo-home:/root/.cargo \
  -v orchard-rustup-home:/root/.rustup \
  "$IMAGE" \
  bash -c '
    if [ ! -x /root/.cargo/bin/cargo ]; then
      # rustup-init pinned by version and checksum, not piped from a
      # script: the toolchain itself comes from rust-toolchain.toml
      case "$(uname -m)" in
        x86_64) target=x86_64-unknown-linux-gnu
          sum=b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55 ;;
        aarch64) target=aarch64-unknown-linux-gnu
          sum=9f608c142e0e38a78957d0661ba1dfaf0b6fb37184cfaa4b9a0aa57af6184282 ;;
        *) echo "no pinned rustup-init for $(uname -m)" >&2; exit 1 ;;
      esac
      curl --proto "=https" --tlsv1.2 -sSfo /tmp/rustup-init \
        "https://static.rust-lang.org/rustup/archive/1.29.3/$target/rustup-init"
      echo "$sum  /tmp/rustup-init" | sha256sum -c --quiet
      chmod +x /tmp/rustup-init
      /tmp/rustup-init -y --profile minimal --default-toolchain none
    fi
    export PATH=/root/.cargo/bin:$PATH
    if [ "$1" = exec ]; then
      shift
      exec "$@"
    fi
    cargo "$@"
  ' _ "$@"
