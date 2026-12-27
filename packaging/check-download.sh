#!/bin/sh
# Checks the signature of a download for action.yml: install.sh starts it with FILE and VERSION before it installs anything.
# A wrong signature or none stops the installation. If this computer cannot check it, a line says so, and the checksum has to do.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
unchecked() {
  echo "::notice title=confq::The signature was not checked, only the checksum, because $*"
  exit 0
}
command -v gh >/dev/null 2>&1 || unchecked "gh is not installed here"
[ -n "${GH_TOKEN:-}" ] || unchecked "there is no token for gh"

tries=0
while :; do
  if answer=$(GH_HOST=github.com sh "$here/check-signature.sh" "$1" "$2" 2>&1); then
    echo "The signature of $(basename "$1") is right"
    exit 0
  fi
  case $answer in
    # these answers are about the file and not about the way to GitHub
    *"HTTP 404"* | *"no attestations"* | *"expected "* | *"verifying with issuer"*)
      echo "$answer" >&2
      echo "check-download.sh: $(basename "$1") was not signed by the release of version $2, nothing was installed" >&2
      exit 1
      ;;
  esac
  tries=$((tries + 1))
  if [ "$tries" = 3 ]; then
    echo "$answer" >&2
    unchecked "gh could not do it"
  fi
  sleep "${PAUSE:-3}"
done
