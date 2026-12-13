#!/usr/bin/env bash
# Make Tessera's Android release signing key, once, on macOS.
#
# Every release APK (io.github.tessera_emu.tessera, .beta and .dev) is
# signed with this one key. If it is lost, people can't update Tessera
# without uninstalling it first, so it lives in 1Password and nowhere
# else. Running this script again after it has worked stops at the check
# for the 1Password item; it never makes a second key.
#
# What it does:
#   1. Checks for op (1Password CLI, signed in), gh (signed in, with access
#      to tessera-emu/tessera's secrets), keytool (a JDK) and base64.
#   2. Creates the 1Password item "Tessera Android release key" (category
#      Password) with a password 1Password generates (32 letters and
#      digits), in the vault you pick.
#   3. Makes the keystore in a temporary folder: PKCS12, alias "tessera",
#      RSA 4096, valid 10,000 days. The password goes to keytool through an
#      environment variable, never as an argument.
#   4. Attaches the keystore to the item as the file "tessera-release.p12",
#      with the fields alias = tessera and type = PKCS12.
#   5. Sets the GitHub Actions secrets TESSERA_ANDROID_KEYSTORE (the .p12,
#      base64 on one line) and TESSERA_ANDROID_KEYSTORE_PASSWORD, piped in.
#   6. Checks the keystore opens, the copy in 1Password matches it, and both
#      secrets are listed; prints the certificate's SHA-256 fingerprint,
#      which is public.
#   7. Deletes the temporary folder and forgets the password.
# The password is never printed or logged.
#
# Restoring the key from 1Password (to set the secrets again, or to sign
# an APK by hand):
#   op read --out-file tessera-release.p12 \
#     "op://<vault>/Tessera Android release key/tessera-release.p12"
#   base64 -i tessera-release.p12 | tr -d '\n' \
#     | gh secret set TESSERA_ANDROID_KEYSTORE --repo tessera-emu/tessera
#   op read "op://<vault>/Tessera Android release key/password" \
#     | gh secret set TESSERA_ANDROID_KEYSTORE_PASSWORD --repo tessera-emu/tessera
#   rm -P tessera-release.p12
# The key's alias is "tessera"; the store and key share the one password.
# build-apk.ps1 signs with it when TESSERA_ANDROID_KEYSTORE_FILE and
# TESSERA_ANDROID_KEYSTORE_PASSWORD are set; the release workflow sets them
# from the secrets for a tag.

set -euo pipefail

TITLE="Tessera Android release key"
REPO="tessera-emu/tessera"
FILE="tessera-release.p12"
ALIAS="tessera"
KEYTOOL="${KEYTOOL:-keytool}"

die() { printf 'Stopped: %s\n' "$*" >&2; exit 1; }
step() { printf '\n== %s\n' "$*"; }

# --- 1. Tools -----------------------------------------------------------
step "Checking the tools"
command -v op >/dev/null || die "the 1Password CLI (op) isn't installed: brew install 1password-cli"
command -v gh >/dev/null || die "the GitHub CLI (gh) isn't installed: brew install gh"
command -v base64 >/dev/null || die "base64 isn't installed"
# macOS ships a /usr/bin/keytool that only says no Java is installed.
"$KEYTOOL" -help >/dev/null 2>&1 ||
    die "keytool needs a JDK (brew install --cask temurin), or set KEYTOOL to one's keytool"
op whoami >/dev/null 2>&1 || die "op isn't signed in: run 'op signin' (or turn on the 1Password app's CLI integration)"
gh auth status >/dev/null 2>&1 || die "gh isn't signed in: run 'gh auth login'"
gh secret list --repo "$REPO" >/dev/null 2>&1 ||
    die "gh can't read $REPO's Actions secrets; it needs admin access to the repository"
echo "op, gh, keytool and base64 are ready."

# --- 2. The 1Password item ----------------------------------------------
step "Creating the 1Password item"
if op item get "$TITLE" >/dev/null 2>&1 || op item get "$TITLE" 2>&1 | grep -q "More than one item"; then
    die "1Password already has an item called \"$TITLE\". This script never makes a second key.
If that item has no $FILE attached, an earlier run stopped halfway: delete that item in 1Password and run this again.
To set the GitHub secrets from the existing key, see the restore steps at the top of this script."
fi
echo "Vaults:"
op vault list --format json | plutil -convert xml1 -o - - | grep -A1 '<key>name</key>' | sed -n 's/.*<string>\(.*\)<\/string>.*/  \1/p'
read -r -p "Vault for the key (Enter for your default vault): " VAULT
VAULT_ARGS=()
[[ -n "$VAULT" ]] && VAULT_ARGS=(--vault "$VAULT")

ITEM_JSON="$(op item create --category Password --title "$TITLE" ${VAULT_ARGS[@]+"${VAULT_ARGS[@]}"} \
    --generate-password='letters,digits,32' \
    "alias[text]=$ALIAS" "type[text]=PKCS12" \
    "notesPlain=Signs Tessera's Android releases (io.github.tessera_emu.tessera, .beta, .dev). Never lose or replace this key: without it, people can't update Tessera without uninstalling it. Made by frontends/android/make-release-key.sh." \
    --format json)"
ITEM_ID="$(plutil -extract id raw -o - - <<<"$ITEM_JSON")"
VAULT_ID="$(plutil -extract vault.id raw -o - - <<<"$ITEM_JSON")"
unset ITEM_JSON
echo "Created \"$TITLE\" ($ITEM_ID)."

# From here on, clean up however the script ends.
TMP="$(mktemp -d)"
cleanup() {
    unset TESSERA_KEY_PASSWORD
    if [[ -d "$TMP" ]]; then
        rm -rfP "$TMP" 2>/dev/null || rm -rf "$TMP"
    fi
}
trap cleanup EXIT
trap 'echo; echo "If the item has no $FILE attached yet, delete \"$TITLE\" in 1Password before running this again." >&2' ERR

# --- 3. The keystore ----------------------------------------------------
step "Making the keystore"
TESSERA_KEY_PASSWORD="$(op read "op://$VAULT_ID/$ITEM_ID/password")"
export TESSERA_KEY_PASSWORD
"$KEYTOOL" -genkeypair -keystore "$TMP/$FILE" -storetype PKCS12 \
    -alias "$ALIAS" -keyalg RSA -keysize 4096 -validity 10000 \
    -dname "CN=Tessera, O=tessera-emu" \
    -storepass:env TESSERA_KEY_PASSWORD -keypass:env TESSERA_KEY_PASSWORD
echo "Made $FILE."

# --- 4. Attach it to the item -------------------------------------------
step "Attaching the keystore to 1Password"
# A dot in a field name must be escaped, or op reads it as a section.
op item edit "$ITEM_ID" --vault "$VAULT_ID" "${FILE//./\\.}[file]=$TMP/$FILE" >/dev/null
echo "Attached $FILE to \"$TITLE\"."

# --- 5. GitHub Actions secrets ------------------------------------------
step "Setting the GitHub Actions secrets on $REPO"
base64 -i "$TMP/$FILE" | tr -d '\n' | gh secret set TESSERA_ANDROID_KEYSTORE --repo "$REPO"
printf '%s' "$TESSERA_KEY_PASSWORD" | gh secret set TESSERA_ANDROID_KEYSTORE_PASSWORD --repo "$REPO"

# --- 6. Checks ----------------------------------------------------------
step "Checking"
LISTING="$("$KEYTOOL" -list -v -keystore "$TMP/$FILE" -storetype PKCS12 -alias "$ALIAS" \
    -storepass:env TESSERA_KEY_PASSWORD)" || die "keytool couldn't open the new keystore"
echo "The keystore opens with the password from 1Password."

op read --force --out-file "$TMP/from-1password.p12" "op://$VAULT_ID/$ITEM_ID/$FILE" >/dev/null
MADE="$(shasum -a 256 "$TMP/$FILE" | cut -d' ' -f1)"
STORED="$(shasum -a 256 "$TMP/from-1password.p12" | cut -d' ' -f1)"
[[ "$MADE" == "$STORED" ]] || die "the file in 1Password doesn't match the keystore made here ($STORED vs $MADE)"
echo "The copy in 1Password matches (sha256 $MADE)."

SECRETS="$(gh secret list --repo "$REPO")"
for name in TESSERA_ANDROID_KEYSTORE TESSERA_ANDROID_KEYSTORE_PASSWORD; do
    grep -q "^${name}[[:space:]]" <<<"$SECRETS" || die "gh secret list doesn't show $name"
done
echo "GitHub lists TESSERA_ANDROID_KEYSTORE and TESSERA_ANDROID_KEYSTORE_PASSWORD."

FINGERPRINT="$(sed -n 's/^[[:space:]]*SHA256: //p' <<<"$LISTING" | head -n1)"
[[ -n "$FINGERPRINT" ]] || die "couldn't read the certificate's SHA-256 fingerprint"

# --- 7. Clean up --------------------------------------------------------
trap - ERR
cleanup
trap - EXIT

step "Done"
echo "1Password item: \"$TITLE\" ($ITEM_ID)"
echo "Certificate SHA-256 fingerprint (public):"
echo "  $FINGERPRINT"
