#!/bin/sh
# Runs a command in a headless Mutter on a private D-Bus session, so that no window opens on the
# desktop. Example: scripts/headless.sh cargo test -p mden-ui -- --ignored
# Mutter's log and the scratch home folder are kept in target/headless.
set -eu
display=mden-headless
if [ "${MDEN_HEADLESS_LOG:-}" ]; then
    # Mutter maximises windows that nearly fill the monitor after their first layout.
    gsettings set org.gnome.mutter auto-maximize false
    # Larger than GPUI's default window, which Mutter would otherwise constrain.
    mutter --headless --wayland --no-x11 --virtual-monitor 2560x1440 \
        --wayland-display "$display" >"$MDEN_HEADLESS_LOG" 2>&1 &
    mutter=$!
    tries=0
    until [ -S "$XDG_RUNTIME_DIR/$display" ]; do
        tries=$((tries + 1))
        if [ "$tries" -gt 100 ] || ! kill -0 "$mutter" 2>/dev/null; then
            echo "Mutter did not start, see $MDEN_HEADLESS_LOG" >&2
            exit 1
        fi
        sleep 0.1
    done
    status=0
    env -u DISPLAY WAYLAND_DISPLAY="$display" "$@" || status=$?
    kill "$mutter"
    wait "$mutter" 2>/dev/null || true
    exit "$status"
fi

root=$(cd "$(dirname "$0")/.." && pwd)
scratch="$root/target/headless"
rm -rf "$scratch/home"
mkdir -p "$scratch/home/config" "$scratch/home/data" "$scratch/home/cache" "$scratch/home/state"
runtime="/run/user/$(id -u)"
# Wayland socket paths are limited to 108 bytes: keep the runtime folder short.
run=$(mktemp -d "$runtime/$display.XXXXXX")
# The private bus mounts the document portal and gvfs there: unmount them first.
trap 'for mount in "$run/doc" "$run/gvfs"; do fusermount3 -u "$mount" 2>/dev/null || true; done; rm -rf -- "$run"' EXIT
# Screen casts of the headless monitor go through the user's PipeWire.
if [ -e "$runtime/pipewire-0" ]; then
    ln -s "$runtime/pipewire-0" "$run/pipewire-0"
fi
env -i PATH="$PATH" HOME="$scratch/home" LANG="${LANG:-C.UTF-8}" \
    CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" \
    XDG_CONFIG_HOME="$scratch/home/config" XDG_DATA_HOME="$scratch/home/data" \
    XDG_CACHE_HOME="$scratch/home/cache" XDG_STATE_HOME="$scratch/home/state" \
    XDG_RUNTIME_DIR="$run" MDEN_HEADLESS_LOG="$scratch/mutter.log" \
    dbus-run-session -- "$root/scripts/headless.sh" "$@"
