#!/usr/bin/env bash
# Makes the Mac release's signing certificate, once, and stores it as two
# GitHub repository secrets (MACOS_CERT_P12, MACOS_CERT_PASSWORD) for the
# release build.
#
#   packaging/macos/make-cert.sh
#
# Why: macOS ties Screen Recording and Accessibility to the certificate an app
# is signed with. One fixed certificate means updates keep those permissions.
# It is a self-signed certificate (free), not an Apple Developer ID.
#
# Keep the backup it writes to ~/.everywhere-signing/ (or in a password
# manager). Without it, a new certificate means everyone allows the
# permissions once more. Never commit it. Needs openssl and the GitHub CLI
# (gh), signed in to the repository's account.
set -euo pipefail
cd "$(dirname "$0")/../.."
DIR="$HOME/.everywhere-signing"
if [ -e "$DIR/everywhere-signing.p12" ]; then
  echo "A certificate already exists in $DIR; not making a new one."
  echo "To upload it again: rerun with UPLOAD_ONLY=1."
  [ "${UPLOAD_ONLY:-}" = 1 ] || exit 1
else
  mkdir -p "$DIR"
  chmod 700 "$DIR"
  umask 077
  cat > "$DIR/cert.cnf" <<'EOF'
[req]
distinguished_name = dn
x509_extensions = v3
prompt = no
[dn]
CN = Everywhere Signing
[v3]
basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
EOF
  openssl rand -hex 24 > "$DIR/p12-password"
  openssl req -x509 -newkey rsa:3072 -nodes -days 7300 -config "$DIR/cert.cnf" \
    -keyout "$DIR/key.pem" -out "$DIR/cert.pem" 2> /dev/null
  # -legacy: the macOS keychain cannot read OpenSSL 3's default encryption.
  openssl pkcs12 -export -legacy -inkey "$DIR/key.pem" -in "$DIR/cert.pem" \
    -out "$DIR/everywhere-signing.p12" -passout "file:$DIR/p12-password" 2> /dev/null \
    || openssl pkcs12 -export -inkey "$DIR/key.pem" -in "$DIR/cert.pem" \
      -out "$DIR/everywhere-signing.p12" -passout "file:$DIR/p12-password"
  rm "$DIR/key.pem" "$DIR/cert.cnf"
  echo "Made the certificate; backup in $DIR"
fi
base64 < "$DIR/everywhere-signing.p12" | tr -d '\n' | gh secret set MACOS_CERT_P12
tr -d '\n' < "$DIR/p12-password" | gh secret set MACOS_CERT_PASSWORD
echo "Saved as GitHub secrets MACOS_CERT_P12 and MACOS_CERT_PASSWORD."
echo "Fingerprint: $(openssl x509 -in "$DIR/cert.pem" -noout -fingerprint -sha1 | cut -d= -f2)"
