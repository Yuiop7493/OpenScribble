#!/bin/sh
# Compiles the app and packs it, with ONNX Runtime, in one file that runs on
# any Linux distribution from 2020 on (glibc 2.31):
# dist/OpenScribble-<version>-x86_64.AppImage. It needs cargo, cargo-zigbuild,
# squashfs-tools and two files in target/release (README.md says where to get
# them).
set -eu
cd "$(dirname "$0")/../.."
target=${CARGO_TARGET_DIR:-target}

for file in libonnxruntime.so runtime-x86_64; do
    if [ ! -f "$target/release/$file" ]; then
        echo "$target/release/$file is missing: README.md says where to get it." >&2
        exit 1
    fi
done

cargo zigbuild --release --locked --target x86_64-unknown-linux-gnu.2.31

folder=$target/AppDir
rm -rf "$folder"
install -D "$target/x86_64-unknown-linux-gnu/release/openscribble" \
    "$target/release/libonnxruntime.so" -t "$folder/usr/bin"
install -Dm644 LICENSE assets/fonts/LICENSE-*.txt vendor/cosmic-text/LICENSE-MIT \
    packaging/windows/LICENSE-onnxruntime.txt -t "$folder/usr/share/licenses/openscribble"
install -m644 packaging/openscribble.desktop assets/openscribble.svg "$folder"
ln -s openscribble.svg "$folder/.DirIcon"
ln -s usr/bin/openscribble "$folder/AppRun"

mksquashfs "$folder" "$target/app.squashfs" -noappend -root-owned -quiet \
    -comp zstd -Xcompression-level 19
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)
app=dist/OpenScribble-$version-x86_64.AppImage
mkdir -p dist
cat "$target/release/runtime-x86_64" "$target/app.squashfs" > "$app"
chmod +x "$app"
echo "Done: $app"
