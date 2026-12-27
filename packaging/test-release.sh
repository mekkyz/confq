#!/usr/bin/env bash
# Tries check-release.sh with a small release and a stand-in for gh. Nothing goes to GitHub.
set -euo pipefail

script=$(cd "$(dirname "$0")" && pwd)/check-release.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/bin"
cat > "$work/bin/gh" <<'SH'
#!/bin/sh
echo "$*" >> "$WORK/asked"
case "$1 $2" in
  "api repos/mekkyz/confq/commits/refs/tags/v1.0.0") echo 0a1b ;;
  api*) exit 1 ;;
  "attestation verify") case $3 in *"${UNSIGNED:-none}"*) echo "Error: expected SourceRepositoryDigest" >&2; exit 1 ;; esac ;;
esac
SH
chmod +x "$work/bin/gh"

problems=0
fresh() {
  rm -rf "$work/files" "$work/asked"
  mkdir -p "$work/files/winget"
  for name in a.tar.gz a.tar.gz.sbom.json b.zip; do echo "$name" > "$work/files/$name"; done
  (cd "$work/files" && sha256sum -- a.tar.gz a.tar.gz.sbom.json b.zip > checksums.txt)
  touch "$work/files/registries.tar" "$work/files/winget/a.yaml"
}
try() { # EXIT_CODE EXPECTED_WORDS TEXT ARGUMENT...
  local wanted=$1 words=$2 text=$3 code=0
  shift 3
  WORK=$work PAUSES=0 PATH=$work/bin:$PATH "$script" "$@" > "$work/log" 2>&1 || code=$?
  if [ "$code" = "$wanted" ] && grep -qF -- "$words" "$work/log"; then
    echo "ok       $text"
  else
    echo "PROBLEM  $text: exit code $code"
    sed 's/^/         /' "$work/log"
    problems=$((problems + 1))
  fi
}
image=oci://ghcr.io/mekkyz/confq@sha256:0a

fresh
try 0 "ok  $work/files/b.zip" "a release that is signed" "$work/files" v1.0.0
[ "$(grep -c -- "--source-ref refs/tags/v1.0.0 --deny-self-hosted-runners --source-digest 0a1b$" "$work/asked")" = 3 ] || {
  echo "PROBLEM  gh was not asked about each file and the commit of the tag"
  problems=$((problems + 1))
}
rm "$work/files/a.tar.gz.sbom.json"
try 0 "ok  $work/files/a.tar.gz" "without the crate list, as between the jobs" "$work/files" v1.0.0
try 0 "ok  $image" "an image" "$image" v1.0.0
try 1 "there is no tag v2.0.0" "a tag that is not there" "$image" v2.0.0
export UNSIGNED=b.zip
try 1 "b.zip is not signed for v1.0.0 and the commit 0a1b" "a file for another commit" "$work/files" v1.0.0
UNSIGNED=sha256:0a
try 1 "is not signed" "an image for another commit" oci://ghcr.io/mekkyz/confq@sha256:0b "$image" v1.0.0
unset UNSIGNED
echo x > "$work/files/new.zip"
try 1 "new.zip is not in checksums.txt" "a file that somebody added" "$work/files" v1.0.0
fresh
echo x >> "$work/files/b.zip"
try 1 "another checksum" "a file that somebody changed" "$work/files" v1.0.0
rm "$work/files/b.zip"
try 1 "b.zip is missing" "a file that is not there" "$work/files" v1.0.0

echo "problems: $problems"
[ "$problems" = 0 ]
