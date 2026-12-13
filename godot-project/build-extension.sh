#!/bin/sh
# Builds the extension and puts it where the Godot project expects it.
#
#     ./godot-project/build-extension.sh          # the release build
#     ./godot-project/build-extension.sh debug    # the debug build
#
# The Godot project loads the library from `godot-project/bin/`, and the
# `.gdextension` file points at the files by name. The names written here are
# the same ones used by the binaries attached to a GitHub Release, so a local
# build and a downloaded one are interchangeable.

set -eu

profile=release
if [ "${1:-}" = "debug" ]; then
    profile=debug
fi

root=$(dirname "$0")/..
cd "$root"

echo "building the extension ($profile)"
cargo build --profile "$profile" -p pool-godot

case "$(uname -s)" in
    Darwin) platform=macos; extension=dylib ;;
    MINGW*|MSYS*|CYGWIN*) platform=windows; extension=dll ;;
    *) platform=linux; extension=so ;;
esac

case "$(uname -m)" in
    x86_64|amd64) arch=x86_64 ;;
    aarch64|arm64) arch=arm64 ;;
    *) arch=$(uname -m) ;;
esac

# The MSVC toolchain drops the `lib` prefix on a cdylib; the GNU one does not.
built="target/$profile/libpool_godot.$extension"
if [ ! -f "$built" ]; then
    built="target/$profile/pool_godot.$extension"
fi

case "$platform" in
    # A local macOS build is one slice; the released dylib is lipo'd into a
    # universal one. Both go by the same name because the manifest has one
    # macOS entry.
    macos) name="libpool_godot.macos.universal.$extension" ;;
    windows) name="pool_godot.windows.$arch.$extension" ;;
    linux) name="libpool_godot.linux.$arch.$extension" ;;
esac

cp "$built" "godot-project/bin/$name"
echo "copied $built to godot-project/bin/$name"

# Godot reads the list of extensions to load from this file. The editor writes
# it when it opens the project, but a headless run needs it to be there.
mkdir -p godot-project/.godot
echo "res://bin/pool_godot.gdextension" > godot-project/.godot/extension_list.cfg
echo "wrote godot-project/.godot/extension_list.cfg"
