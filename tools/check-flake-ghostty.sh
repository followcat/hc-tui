#!/bin/sh
# The flake pins Ghostty on its own, since flakes fetched from GitHub have no
# submodules. Fails when Nix would build another commit than vendor/ghostty.
# Needs jq.
set -eu
cd "$(dirname "$0")/.."
submodule=$(git rev-parse HEAD:vendor/ghostty)
flake=$(jq -r .nodes.ghostty.locked.rev flake.lock)
if [ "$flake" != "$submodule" ]; then
    echo "flake.lock builds Ghostty $flake, vendor/ghostty is $submodule" >&2
    echo "set inputs.ghostty.url in flake.nix to the latter, then run: nix flake lock" >&2
    exit 1
fi
