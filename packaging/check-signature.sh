#!/bin/sh
# Stops if a file, or an image such as oci://ghcr.io/mekkyz/confq@sha256:0a, was not signed by the release of this version.
# With a COMMIT, the release has to be the one of this commit too. Needs gh, and a token for it in GH_TOKEN.
set -eu

[ $# -ge 2 ] || {
  echo "Usage: check-signature.sh FILE VERSION [COMMIT]" >&2
  exit 2
}
repository=mekkyz/confq
gh attestation verify "$1" --repo "$repository" --signer-workflow "$repository/.github/workflows/release.yml" \
  --source-ref "refs/tags/v${2#v}" --deny-self-hosted-runners ${3:+--source-digest "$3"}
