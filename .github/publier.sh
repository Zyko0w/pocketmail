#!/usr/bin/env bash
# Publie la version courante dans les « Releases » du dépôt : publier.sh DOSSIER
# Ne fait rien si cette version existe déjà, ou si les clés de signature manquent.
set -euo pipefail
dir=$1
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
tag="v$version"
if gh release view "$tag" >/dev/null 2>&1; then echo "$tag est déjà publiée."; exit; fi
setup=$(find "$dir" -name '*-setup.exe' | head -1)
apk=$(find "$dir" -name '*.apk' | head -1)
if [ ! -s "$setup.sig" ] || [ "${SIGNED_APK:-}" != true ]; then
  echo "::warning::Version $version non publiée : clés de signature absentes (voir docs/publier.md)."
  exit
fi
mkdir -p sortie
cp "$setup" "sortie/PocketMail_${version}_x64-setup.exe"
cp "$setup.sig" "sortie/PocketMail_${version}_x64-setup.exe.sig"
cp "$apk" "sortie/PocketMail_$version.apk"
notes=$(awk -v v="## $version" '$0 == v {on=1; next} /^## / {on=0} on' NOUVEAUTES.md | sed '/./,$!d')
[ -n "$notes" ] || { echo "Ajoutez une section « ## $version » dans NOUVEAUTES.md." >&2; exit 1; }
url="https://github.com/$GITHUB_REPOSITORY/releases/download/$tag"
jq -n --arg v "$version" --arg n "$notes" --arg d "$(date -u +%FT%TZ)" --arg u "$url" \
  --arg s "$(cat "$setup.sig")" --arg h "$(sha256sum "$apk" | cut -d' ' -f1)" '{
    version: $v, notes: $n, pub_date: $d,
    platforms: {"windows-x86_64": {signature: $s, url: "\($u)/PocketMail_\($v)_x64-setup.exe"}},
    android: {url: "\($u)/PocketMail_\($v).apk", sha256: $h}
  }' > sortie/latest.json
gh release create "$tag" --target "$GITHUB_SHA" --title "Pocket Mail $version" --notes "$notes" sortie/*
