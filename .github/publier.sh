#!/usr/bin/env bash
# Publication de la version courante dans les « Releases » du dépôt, en trois temps :
#   publier.sh verifier         : faut-il publier ? (rien si la version existe ou si les clés manquent)
#   publier.sh signer DOSSIER   : signe l'installateur et l'APK ; seule étape qui voit les clés
#   publier.sh publier DOSSIER  : envoie les fichiers signés
set -euo pipefail
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
tag="v$version"
# Empreinte du certificat Android. Une autre clé bloquerait la mise à jour de tous les téléphones.
android_cert=ec5abdbe44eea03c6dc2950eda6891d7f7cea667ddad955a0534404b214c3944
exe="sortie/PocketMail_${version}_x64-setup.exe"
apk="sortie/PocketMail_$version.apk"

case "$1" in
verifier)
  if gh release view "$tag" >/dev/null 2>&1; then echo "$tag est déjà publiée."
  elif [ "${KEYS:-}" != true ]; then echo "::warning::Version $version non publiée : clés de signature absentes (voir docs/publier.md)."
  else echo "publier=true" >> "$GITHUB_OUTPUT"; fi ;;

signer)
  mkdir -p sortie
  cp "$(find "$2" -name '*-setup.exe' | head -1)" "$exe"
  # La version entre dans la signature : l'application refuse une ancienne version annoncée comme neuve.
  windows/node_modules/.bin/tauri signer sign --app-version "$version" "$PWD/$exe" >/dev/null
  base64 -d < "$exe.sig" | grep -aqP "\tversion:\Q$version\E(\t|$)" || { echo "La version manque dans la signature." >&2; exit 1; }
  # Identifiant de la clé, au même endroit dans la signature et dans la clé publique de l'application.
  id() { base64 -d | sed -n 2p | base64 -d | od -An -tx1 -j2 -N8; }
  [ "$(id < "$exe.sig")" = "$(id <<< "$UPDATE_PUBKEY")" ] || { echo "La clé Windows ne correspond pas à POCKETMAIL_UPDATE_PUBKEY." >&2; exit 1; }

  tools=$(find "${ANDROID_HOME:-$ANDROID_SDK_ROOT}/build-tools" -name apksigner | sort -V | tail -1)
  keys=$(mktemp); trap 'rm -f "$keys"' EXIT
  base64 -d <<< "$KEYSTORE" > "$keys"
  "$tools" sign --ks "$keys" --ks-key-alias pocketmail --ks-pass env:KEYSTORE_PASSWORD --out "$apk" "$(find "$2" -name '*.apk' | head -1)"
  rm -f "$apk.idsig"
  "$tools" verify --print-certs "$apk" | grep -q "SHA-256 digest: ${ANDROID_CERT:-$android_cert}" || { echo "L'APK ne porte pas la clé attendue." >&2; exit 1; } ;;

publier)
  notes=$(awk -v v="## $version" '$0 == v {on=1; next} /^## / {on=0} on' NOUVEAUTES.md | sed '/./,$!d')
  [ -n "$notes" ] || { echo "Ajoutez une section « ## $version » dans NOUVEAUTES.md." >&2; exit 1; }
  url="https://github.com/$GITHUB_REPOSITORY/releases/download/$tag"
  jq -n --arg v "$version" --arg n "$notes" --arg d "$(date -u +%FT%TZ)" --arg u "$url" \
    --arg s "$(cat "$exe.sig")" --arg h "$(sha256sum "$apk" | cut -d' ' -f1)" '{
      version: $v, notes: $n, pub_date: $d,
      platforms: {"windows-x86_64": {signature: $s, url: "\($u)/PocketMail_\($v)_x64-setup.exe"}},
      android: {url: "\($u)/PocketMail_\($v).apk", sha256: $h}
    }' > sortie/latest.json
  gh release create "$tag" --target "$GITHUB_SHA" --title "Pocket Mail $version" --notes "$notes" sortie/* ;;
esac
