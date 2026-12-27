#!/usr/bin/env bash
# Tests sur l'appareil ou l'émulateur branché (x86_64) : instrumentés, puis l'APK de production.
set -euo pipefail
cd "$(dirname "$0")"
out=build/smoke; mkdir -p $out
trap 'adb logcat -d > $out/logcat.txt; adb exec-out screencap -p > $out/fin.png' EXIT
# L'écran d'accueil de l'émulateur se fige parfois : sa fenêtre d'erreur masquerait l'application. Les
# plantages et blocages de Pocket Mail sont cherchés dans le journal, plus bas.
adb shell settings put global hide_error_dialogs 1
./gradlew -Pabis=x86_64 :app:connectedDebugAndroidTest :app:assembleRelease
app=app.pocket.mail
adb uninstall $app >/dev/null 2>&1 || true
adb install app/build/outputs/apk/release/app-release.apk
# Ferme une éventuelle fenêtre d'erreur déjà affichée.
adb shell am force-stop com.google.android.apps.nexuslauncher || true
adb logcat -c
adb shell am start -W -n $app/.MainActivity

# Attend un texte à l'écran, puis affiche le centre de sa zone.
find_text() {
  for _ in $(seq 30); do
    adb shell uiautomator dump /sdcard/ui.xml >/dev/null 2>&1 || true
    xy=$(adb exec-out cat /sdcard/ui.xml | tr '>' '\n' | grep -F "$1" | grep -oE 'bounds="[^"]+"' | tail -1 | tr -c '0-9\n' ' ' | awk '{print int(($1+$3)/2), int(($2+$4)/2)}')
    if [ -n "$xy" ]; then echo "$xy"; return; fi
    sleep 1
  done
  echo "introuvable à l'écran : $1" >&2; return 1
}
tap() { local xy; xy=$(find_text "$1"); adb shell input tap $xy; }

tap 'Ajouter un compte'
tap 'EditText'
# Domaine hors de la liste intégrée : passe par HTTPS et la vérification des certificats d'Android.
adb shell input text 'test@posteo.de'
adb exec-out screencap -p > $out/ajout.png
tap 'text="Continuer"'
find_text 'Se connecter' >/dev/null
find_text 'posteo' >/dev/null
adb exec-out screencap -p > $out/connexion.png
adb shell dumpsys meminfo $app | grep -E 'TOTAL PSS' || true
adb shell am start -W -n $app/.MainActivity | grep -E 'TotalTime' || true
if adb logcat -d | grep -E 'FATAL EXCEPTION|Fatal signal|UnsatisfiedLink|ANR in app\.pocket\.mail'; then exit 1; fi
echo OK
