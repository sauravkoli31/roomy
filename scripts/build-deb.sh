#!/usr/bin/env bash
# Build Debian packages of folder-size inside Docker.
#
# Usage: scripts/build-deb.sh [amd64|arm64|all]   (default: all)
#
# The .deb files land in dist/. Cargo's registry and each architecture's
# target dir live in named Docker volumes so rebuilds are incremental.
# A non-native architecture builds under QEMU emulation and is slow.
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
dist="$repo/dist"

case "${1:-all}" in
    amd64) arches=(amd64) ;;
    arm64) arches=(arm64) ;;
    all) arches=(amd64 arm64) ;;
    *)
        echo "usage: $0 [amd64|arm64|all]" >&2
        exit 2
        ;;
esac

mkdir -p "$dist"
outputs=()

for arch in "${arches[@]}"; do
    image="folder-size-deb:$arch"
    echo "==> Building $image"
    docker buildx build --platform "linux/$arch" --load -t "$image" "$repo/packaging/linux"

    echo "==> Packaging for $arch"
    # The source is mounted read-only; cargo writes only to the target volume.
    # The .deb is copied into the bind-mounted dist dir and chowned to the host user.
    docker run --rm --platform "linux/$arch" \
        -v "$repo:/src:ro" \
        -v "$dist:/dist" \
        -v folder-size-cargo:/usr/local/cargo/registry \
        -v "folder-size-target-$arch:/target" \
        -e CARGO_TARGET_DIR=/target \
        -e HOST_UID="$(id -u)" \
        -e HOST_GID="$(id -g)" \
        -w /src \
        "$image" \
        bash -euo pipefail -c '
            # cargo deb prints the path of the .deb on stdout; build logs go to stderr.
            deb="$(cargo deb --locked --output /target/debian | tail -n 1)"
            [ -f "$deb" ] || { echo "cargo deb did not report a .deb path" >&2; exit 1; }
            cp "$deb" /dist/
            chown "$HOST_UID:$HOST_GID" "/dist/$(basename "$deb")"
            echo "$(basename "$deb")" > /dist/.last-$(dpkg --print-architecture)
        '
    name="$(cat "$dist/.last-$arch")"
    rm -f "$dist/.last-$arch"
    outputs+=("$dist/$name")
done

echo
echo "Built:"
for f in "${outputs[@]}"; do
    echo "  $f"
done
