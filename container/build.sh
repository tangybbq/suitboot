#!/bin/bash
# SPDX-License-Identifier: Apache-2.0

# Make or update the image of the development container, for `run.sh`.
#
# Any arguments go to `podman build`. For example, `--pull --no-cache` also
# updates Ubuntu, its packages and Claude Code.

set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)

exec podman build --tag suitboot-dev --file "$here/Containerfile" "$@" "$here"
