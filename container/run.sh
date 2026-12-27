#!/bin/bash
# SPDX-License-Identifier: Apache-2.0

# Run something in the development container, to limit what a mistake can damage.
#
#   container/run.sh              start a shell
#   container/run.sh COMMAND...   run one command, such as `claude`
#
# Run `container/build.sh` first, to make the image.
#
# It can only change this repository, `../suitsign` if that is there, and its own
# volumes. It has no credentials to push with. It can still delete everything in
# both, so keep another clone of each.
#
# CPUS and MEMORY change the limits. The memory of the Podman machine is a limit
# as well: see `podman machine set --memory`.

set -euo pipefail

image=suitboot-dev
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
repo=$(dirname "$here")

if [ ! -f "$repo/suitboot/Cargo.toml" ] || [ ! -d "$repo/.git" ]; then
    echo "$repo is not a clone of suitboot" >&2
    exit 1
fi

args=(
    --rm --init --interactive
    --cpus "${CPUS:-6}"
    --memory "${MEMORY:-6g}"
    --volume "$repo:/work/suitboot"
    # Builds for Linux stay apart from those of the host.
    --volume suitboot-target:/work/suitboot/target
    --volume suitboot-cargo:/usr/local/cargo/registry
    # The versions of Lean that elan installs, and which is the default.
    --volume suitboot-elan:/root/.elan
    --volume suitboot-claude:/root/.claude
)
if [ -t 0 ] && [ -t 1 ]; then
    args+=(--tty)
    . "$here/terminal.sh"
fi

# Git on the host runs what these say, so the container must not change them.
protect_git() {
    local path
    for path in config hooks; do
        if [ -e "$1/.git/$path" ]; then
            args+=(--volume "$1/.git/$path:$2/.git/$path:ro")
        fi
    done
}
protect_git "$repo" /work/suitboot

suitsign=$(dirname "$repo")/suitsign
if [ -d "$suitsign" ]; then
    args+=(--volume "$suitsign:/work/suitsign")
    protect_git "$suitsign" /work/suitsign
fi

# These are only for reading, and only if they are there.
mcuboot=$(dirname "$repo")/mcuboot
if [ -d "$mcuboot" ]; then
    args+=(--volume "$mcuboot:/work/mcuboot:ro")
fi
if [ -f "$HOME/.claude/CLAUDE.md" ]; then
    args+=(--volume "$HOME/.claude/CLAUDE.md:/root/.claude/CLAUDE.md:ro")
fi

if [ $# -eq 0 ]; then
    set -- bash
fi
exec podman run "${args[@]}" "$image" "$@"
