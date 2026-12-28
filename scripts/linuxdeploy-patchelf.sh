#!/bin/sh
# linuxdeploy rewrites the RPATH of every ELF it bundles. patchelf corrupts
# Bun --compile executables by relocating their dynamic section, which breaks
# the sidecar and makes the next ldd pass abort. Leave the sidecar untouched
# and delegate all other calls to linuxdeploy's bundled patchelf.

set -eu

target=""
for arg in "$@"; do
  target="$arg"
done

case "$target" in
  */usr/bin/mixchat-bun)
    case "${1:-}" in
      --print-rpath|--set-rpath)
        exit 0
        ;;
    esac
    ;;
esac

# The AppImage runtime extracts patchelf beside the running linuxdeploy binary.
ppid_exe="$(readlink "/proc/$PPID/exe" 2>/dev/null || true)"
if [ -n "$ppid_exe" ]; then
  bundled="$(dirname "$ppid_exe")/patchelf"
  if [ -x "$bundled" ]; then
    exec "$bundled" "$@"
  fi
fi

if [ -n "${APPDIR:-}" ] && [ -x "$APPDIR/usr/bin/patchelf" ]; then
  exec "$APPDIR/usr/bin/patchelf" "$@"
fi

exec patchelf "$@"
