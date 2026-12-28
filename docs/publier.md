# Publier une version

Le code et les versions sont dans ce dépôt. Une nouvelle version sort **toute seule** quand le numéro change sur `main` ; les applications la proposent ensuite à l'ouverture.

## À chaque version

1. Changez `version` en haut de `Cargo.toml` (seul endroit).
2. Ajoutez une section du même numéro dans `NOUVEAUTES.md`.
3. Envoyez sur `main`. GitHub construit, teste, signe et publie.

Sans changement de numéro, rien n'est publié.

## Une seule fois : les clés

Elles prouvent qu'une mise à jour vient de vous. **Perdues, elles empêchent toute mise à jour** : gardez-en une copie en lieu sûr. Ne les mettez jamais dans le dépôt.

**Windows.** Sur votre PC, dans un terminal :

```sh
npx tauri signer generate -w %USERPROFILE%\.tauri\pocketmail.key
```

**Android.** Avec le `keytool` fourni par Java :

```sh
keytool -genkeypair -keystore pocketmail.jks -alias pocketmail -keyalg RSA -keysize 4096 -validity 10000
```

Puis dans le dépôt GitHub, *Settings → Secrets and variables → Actions* :

| Onglet | Nom | Valeur |
| --- | --- | --- |
| Secrets | `TAURI_SIGNING_PRIVATE_KEY` | contenu de `pocketmail.key` |
| Secrets | `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | son mot de passe |
| Variables | `POCKETMAIL_UPDATE_PUBKEY` | contenu de `pocketmail.key.pub` |
| Secrets | `POCKETMAIL_KEYSTORE_BASE64` | `pocketmail.jks` en base64 (PowerShell : `[Convert]::ToBase64String([IO.File]::ReadAllBytes("pocketmail.jks")) \| Set-Clipboard`) |
| Secrets | `POCKETMAIL_KEYSTORE_PASSWORD` | son mot de passe |

Seule l'étape de signature voit ces clés. L'empreinte de la clé Android est fixée dans `.github/publier.sh` : une autre clé y bloque la publication.

Le numéro de version est signé avec l'installateur, et l'application le vérifie : pour signer à la main, ajoutez `--app-version` à `tauri signer sign`.

Enfin, *Actions → Build → Run workflow* sur `main` publie la version en attente.

Le dépôt doit être public : les applications y lisent les mises à jour sans compte.
