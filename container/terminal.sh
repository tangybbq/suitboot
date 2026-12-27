# SPDX-License-Identifier: Apache-2.0

# Sourced by `run.sh` and `join.sh`, to describe the terminal to the container.
#
# Podman only says `TERM=xterm`, which means few colors, and gives no locale,
# which means ASCII. This adds what programs need to `args`.

# The image does not know every terminal. Those that it lacks, such as Ghostty
# and Kitty, are close enough to xterm.
case "${TERM:-}" in
    xterm-256color | screen-256color | tmux-256color | screen | tmux | linux | dumb)
        args+=(--env "TERM=$TERM") ;;
    *)
        args+=(--env TERM=xterm-256color) ;;
esac

for name in COLORTERM TERM_PROGRAM TERM_PROGRAM_VERSION; do
    if [ -n "${!name:-}" ]; then
        args+=(--env "$name=${!name}")
    fi
done

# Ubuntu always has this locale, but it may not have that of the host.
args+=(--env LANG=C.UTF-8)
