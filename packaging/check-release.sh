#!/bin/sh
# Stops if one of these is not signed by the release of this tag, for the commit that the tag names now. A FOLDER has the files of a
# release with their checksums.txt. Needs gh, and a token for it in GH_TOKEN.
# Usage: check-release.sh FOLDER|oci://IMAGE@DIGEST... TAG
set -eu

here=$(cd "$(dirname "$0")" && pwd)
fail() {
  echo "check-release.sh: $*" >&2
  exit 1
}
# the last word is the tag
for tag in "$@"; do :; done
[ $# -ge 2 ] || fail "a FOLDER or an image and the TAG are needed"
commit=$(gh api "repos/mekkyz/confq/commits/refs/tags/$tag" --jq .sha) || fail "there is no tag $tag"
case $commit in *[!0-9a-f]* | '') fail "$commit is no commit" ;; esac

check() { # FILE
  # an attestation can take a moment until it is there
  for pause in ${PAUSES:-5 20 60} none; do
    if sh "$here/check-signature.sh" "$1" "$tag" "$commit"; then
      echo "ok  $1"
      return
    fi
    [ "$pause" = none ] || sleep "$pause"
  done
  fail "$1 is not signed for $tag and the commit $commit"
}

while [ $# -gt 1 ]; do
  case $1 in
    oci://*) check "$1" ;;
    *)
      [ -s "$1/checksums.txt" ] || fail "$1 has no checksums.txt"
      wanted=$(sed 's/^[0-9a-f]*  *//' "$1/checksums.txt")
      # between the jobs of a release, the crate lists are not in the folder, and what belongs to other places is
      found=$(cd "$1" && find . -type f ! -name checksums.txt ! -name registries.tar ! -path './winget/*' | sed 's/^\.\///')
      for file in $found; do
        printf '%s\n' "$wanted" | grep -qxF -- "$file" || fail "$file is not in checksums.txt"
      done
      for file in $wanted; do
        case $file in *.sbom.json) continue ;; esac
        [ -s "$1/$file" ] || fail "$file is missing"
      done
      (cd "$1" && sha256sum --check --strict --quiet --ignore-missing checksums.txt) || fail "$1 has a file with another checksum"
      for file in $found; do check "$1/$file"; done
      ;;
  esac
  shift
done
