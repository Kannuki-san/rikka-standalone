#!/usr/bin/env bash
# Diagnostics only. Does not install, load modules, or modify the system.
set -u
printf 'Kernel: '; uname -srmo
printf 'Session: %s / Wayland: %s\n' "${XDG_SESSION_TYPE:-unset}" "${WAYLAND_DISPLAY:-unset}"
for device in /dev/ntsync /dev/kvm /dev/dri/renderD*; do
    if [[ -e "$device" ]]; then
        printf '%s: read=%s write=%s\n' "$device" "$(test -r "$device" && echo yes || echo no)" "$(test -w "$device" && echo yes || echo no)"
    else
        printf '%s: absent\n' "$device"
    fi
done
for cmd in rustup cargo rustc clang pkg-config slangc readelf wayland-info vulkaninfo; do
    printf '%-14s ' "$cmd"
    command -v "$cmd" || echo missing
done
if command -v pkg-config >/dev/null; then
    for mod in libpipewire-0.3 libspa-0.2 wayland-client xkbcommon libavcodec libavformat; do
        printf '%-20s ' "$mod"
        pkg-config --modversion "$mod" 2>/dev/null || echo unavailable
    done
fi
if command -v rustup >/dev/null; then rustup toolchain list; fi
if command -v pacman >/dev/null; then
    pacman -Q ffmpeg shader-slang libpipewire mesa wayland rustup 2>/dev/null || true
fi
