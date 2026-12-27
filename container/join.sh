#!/bin/bash
# SPDX-License-Identifier: Apache-2.0

# Run something in the development container that `run.sh` already started.
#
#   container/join.sh              start another shell
#   container/join.sh COMMAND...   run one command
#
# If several are running, this joins the newest. The shell ends when the
# container does, which is when the command given to `run.sh` exits.

set -euo pipefail

image=suitboot-dev
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)

# Podman lists them in order of creation, so ask for that and take the last.
ids=$(podman ps --quiet --sort created --filter "ancestor=$image")
if [ -z "$ids" ]; then
    echo "No $image container is running: start one with container/run.sh" >&2
    exit 1
fi
id=${ids##*$'\n'}

args=(--interactive)
if [ -t 0 ] && [ -t 1 ]; then
    args+=(--tty)
    . "$here/terminal.sh"
fi

if [ $# -eq 0 ]; then
    set -- bash
fi
exec podman exec "${args[@]}" "$id" "$@"
