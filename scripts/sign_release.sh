#!/bin/bash
set -euo pipefail

REPO_ROOT="$(git rev-parse --show-toplevel)"
cd "$REPO_ROOT"

# Generate SHA256SUMS for all tracked source files, excluding the generated
# checksum/signature artifacts. Including them would make the checksum file
# verify its own pre-regeneration contents and fail.
git ls-files | grep -v -E '^SHA256SUMS(\.sig)?$' | xargs sha256sum > SHA256SUMS

# Sign the SHA256SUMS file
ssh-keygen -Y sign -f ~/.ssh/id_ed25519_sparkle -n file SHA256SUMS

# Verify the signature
ssh-keygen -Y verify -f allowed_signers -I sparkle-wm-agent -n file -s SHA256SUMS.sig < SHA256SUMS

echo "Signature created and verified successfully."
echo "Files: SHA256SUMS, SHA256SUMS.sig"