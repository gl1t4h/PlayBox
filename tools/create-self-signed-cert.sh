#!/usr/bin/env bash
# Create the self-signed PlayBox code-signing certificate and trust it for the
# current user (Windows, run from Git Bash).
#
# Steps:
#   1. Generate an RSA-3072 key and a self-signed certificate for CN=PlayBox
#      with the Code Signing extended key usage using openssl (Git for Windows
#      includes it). The private key exists only in a temporary folder and in
#      the current user's key store; it is never written into the repository.
#   2. Export the public certificate to installer/playbox-codesign.cer.
#   3. Use tools/CertStoreTool.cs (compiled with the .NET Framework csc.exe)
#      to add the certificate and private key to CurrentUser\My and the public
#      certificate to CurrentUser\Root and CurrentUser\TrustedPublisher.
#
# The certificate and trust entries are per-user and reversible:
#   tools/create-self-signed-cert.sh status   # show whether the cert is installed/trusted
#   tools/create-self-signed-cert.sh trust    # only trust the existing public certificate
#   tools/create-self-signed-cert.sh remove   # remove it from the CurrentUser stores
#
# Windows shows a security confirmation dialog when a program adds a
# certificate to the CurrentUser Root store; approve it to finish trusting.
#
# Other PCs do not trust this self-signed certificate: Windows shows an
# "Unknown publisher" warning until the user trusts the public certificate
# (or the artifacts are signed with a CA-issued certificate).
set -euo pipefail

cd "$(dirname "$0")/.."
REPO_ROOT="$(pwd)"
winpath() { cygpath -w "$1" 2>/dev/null || printf '%s' "$1"; }
CER_REL="installer/playbox-codesign.cer"
CER_WIN="$(winpath "$REPO_ROOT/$CER_REL")"
TOOL_SRC="$(winpath "$REPO_ROOT/tools/CertStoreTool.cs")"
TMPD="$(mktemp -d)"
trap 'rm -rf "$TMPD"' EXIT
TMP_WIN="$(winpath "$TMPD")"
TOOL_EXE="$TMP_WIN\\CertStoreTool.exe"

CSC="/c/Windows/Microsoft.NET/Framework64/v4.0.30319/csc.exe"
if [ ! -f "$CSC" ]; then
  echo "error: .NET Framework compiler not found at $CSC" >&2
  exit 1
fi

MSYS2_ARG_CONV_EXCL='*' "$CSC" /nologo /optimize+ /out:"$TOOL_EXE" /r:System.dll "$TOOL_SRC" || {
  echo "error: compiling tools/CertStoreTool.cs failed" >&2
  exit 1
}

run_tool() {
  MSYS2_ARG_CONV_EXCL='*' "$TOOL_EXE" "$@"
}

cmd="${1:-install}"
case "$cmd" in
  status)
    run_tool status "$CER_WIN"
    exit $?
    ;;
  remove)
    if [ ! -f "$CER_REL" ]; then
      echo "error: $CER_REL not found" >&2
      exit 1
    fi
    run_tool remove "$CER_WIN"
    exit $?
    ;;
  trust)
    if [ ! -f "$CER_REL" ]; then
      echo "error: $CER_REL not found" >&2
      exit 1
    fi
    run_tool trust "$CER_WIN"
    exit $?
    ;;
  install)
    if [ -f "$CER_REL" ] && run_tool status "$CER_WIN" >/dev/null 2>&1; then
      echo "Certificate already installed and trusted for the current user; keeping the existing certificate."
      echo "Run '$0 remove' first to replace it."
      exit 0
    fi
    ;;
  *)
    echo "usage: $0 [install|status|trust|remove]" >&2
    exit 2
    ;;
esac

if ! command -v openssl >/dev/null 2>&1; then
  echo "error: openssl not found (Git for Windows includes it)" >&2
  exit 1
fi

echo "Generating self-signed code-signing certificate (CN=PlayBox, RSA-3072, SHA-256, 3 years) ..."
KEY_WIN="$TMP_WIN\\playbox-key.pem"
CERT_WIN="$TMP_WIN\\playbox-cert.pem"
PFX_WIN="$TMP_WIN\\playbox.pfx"
MSYS2_ARG_CONV_EXCL='*' openssl req -x509 -newkey rsa:3072 -sha256 -days 1095 -nodes \
  -keyout "$KEY_WIN" \
  -out "$CERT_WIN" \
  -subj "/CN=PlayBox" \
  -addext "basicConstraints=critical,CA:FALSE" \
  -addext "keyUsage=critical,digitalSignature" \
  -addext "extendedKeyUsage=codeSigning" \
  -addext "subjectKeyIdentifier=hash" >/dev/null 2>&1
MSYS2_ARG_CONV_EXCL='*' openssl pkcs12 -export \
  -out "$PFX_WIN" \
  -inkey "$KEY_WIN" \
  -in "$CERT_WIN" \
  -passout pass:playbox \
  -certpbe PBE-SHA1-3DES -keypbe PBE-SHA1-3DES -macalg sha1
mkdir -p installer
MSYS2_ARG_CONV_EXCL='*' openssl x509 -in "$CERT_WIN" -outform DER -out "$CER_WIN"
echo "Exported public certificate: $CER_REL"

echo "Installing certificate into CurrentUser\\My and trusting it in Root and TrustedPublisher ..."
run_tool install "$PFX_WIN" playbox "$CER_WIN"
