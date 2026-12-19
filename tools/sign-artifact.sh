#!/usr/bin/env bash
# Sign a PlayBox artifact (playbox-launcher.exe or the MSI) with Authenticode.
#
# The default certificate is the self-signed "CN=PlayBox" code-signing cert in
# the current user's Personal store (create and trust it once with
# tools/create-self-signed-cert.sh). Signing uses SHA-256 and an RFC 3161
# timestamp, then verifies the result with the default Windows verification
# policy.
#
# Environment:
#   PLAYBOX_SKIP_SIGN=1          skip signing and print a warning
#   PLAYBOX_SIGN_CERT_SUBJECT    certificate subject (default CN=PlayBox)
#   PLAYBOX_SIGN_CERT_SHA1       certificate thumbprint (overrides subject)
#   PLAYBOX_SIGNTOOL             path to signtool.exe (auto-detected if unset)
#   PLAYBOX_TIMESTAMP_URL        timestamp server (default http://timestamp.digicert.com)
#
# Note: the self-signed certificate only verifies as trusted on a PC where its
# public certificate (installer/playbox-codesign.cer) is in the CurrentUser
# Root and TrustedPublisher stores. Other PCs show "Unknown publisher" until
# the user trusts that certificate or the artifacts are signed with a
# CA-issued certificate.
set -euo pipefail

if [ "$#" -lt 1 ]; then
  echo "usage: $0 <file-to-sign> [...]" >&2
  exit 2
fi

if [ "${PLAYBOX_SKIP_SIGN:-0}" = "1" ]; then
  echo "WARNING: PLAYBOX_SKIP_SIGN=1; artifacts are NOT signed:" >&2
  printf '  %s\n' "$@" >&2
  exit 0
fi

find_signtool() {
  if [ -n "${PLAYBOX_SIGNTOOL:-}" ]; then
    printf '%s\n' "$PLAYBOX_SIGNTOOL"
    return 0
  fi
  local newest="" cand
  for cand in "/c/Program Files (x86)/Windows Kits/10/bin/"*/x64/signtool.exe; do
    if [ -f "$cand" ]; then
      newest="$cand"
    fi
  done
  if [ -n "$newest" ]; then
    printf '%s\n' "$newest"
    return 0
  fi
  if command -v signtool.exe >/dev/null 2>&1; then
    command -v signtool.exe
    return 0
  fi
  if command -v signtool >/dev/null 2>&1; then
    command -v signtool
    return 0
  fi
  return 1
}

SIGNTOOL="$(find_signtool)" || {
  echo "error: signtool.exe not found; install the Windows SDK or set PLAYBOX_SIGNTOOL" >&2
  exit 1
}
TIMESTAMP_URL="${PLAYBOX_TIMESTAMP_URL:-http://timestamp.digicert.com}"

cert_args=()
if [ -n "${PLAYBOX_SIGN_CERT_SHA1:-}" ]; then
  cert_args=(/sha1 "$PLAYBOX_SIGN_CERT_SHA1")
else
  cert_args=(/n "${PLAYBOX_SIGN_CERT_SUBJECT:-PlayBox}")
fi

for file in "$@"; do
  if [ ! -f "$file" ]; then
    echo "error: $file not found" >&2
    exit 1
  fi
  echo "Signing $file with $SIGNTOOL (${cert_args[*]})"
  # MSYS2_ARG_CONV_EXCL stops Git Bash from turning /fd, /tr etc. into paths.
  MSYS2_ARG_CONV_EXCL='*' "$SIGNTOOL" sign /fd sha256 /td sha256 /tr "$TIMESTAMP_URL" "${cert_args[@]}" "$file"
  MSYS2_ARG_CONV_EXCL='*' "$SIGNTOOL" verify /pa /v "$file"
done
echo "Signed and verified: $# artifact(s)"
