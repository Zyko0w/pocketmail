<p align="center">
  <img src="docs/images/logo.png" width="112" alt="Logo Pocket Mail">
</p>

<h1 align="center">Pocket Mail</h1>

<p align="center">
  Client mail pour Windows et Android. Toutes vos boîtes au même endroit,<br>
  sans entasser vos mails sur l'appareil. Rapide, privé, sans télémétrie.
</p>

<p align="center">
  <a href="https://github.com/Zyko0w/pocketmail/releases/latest"><b>⬇️ Télécharger la dernière version</b></a>
</p>

<p align="center">
  <img alt="Version" src="https://img.shields.io/github/v/release/Zyko0w/pocketmail?label=version&color=2F6AF5">
  <img alt="Windows 10 et 11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078D6">
  <img alt="Android 8 ou plus" src="https://img.shields.io/badge/Android-8%2B-3DDC84?logo=android&logoColor=white">
  <img alt="Cœur en Rust" src="https://img.shields.io/badge/c%C5%93ur-Rust-000000?logo=rust&logoColor=white">
</p>

<p align="center">
  <img src="docs/images/pc.png" width="820" alt="Pocket Mail sur Windows : boîte unifiée, lecture et conversation">
</p>
<p align="center">
  <img src="docs/images/telephone.png" width="820" alt="Pocket Mail sur Android : liste, dossiers, conversation et rédaction chiffrée">
</p>

## Pourquoi Pocket Mail

- **Jamais des gigas de mails.** Ils restent sur le serveur. Seuls les derniers sont gardés, chiffrés, pour être relus tout de suite et sans réseau. Ils s'effacent d'eux-mêmes : 7 jours et 200 Mo par défaut, réglable jusqu'à « jamais ».
- **Léger.** Un cœur en Rust et le moteur web déjà présent dans Windows, sans navigateur embarqué.
- **Privé.** Images distantes bloquées, liens débarrassés du pistage, aucune télémétrie.

## Fonctionnalités

| | |
| --- | --- |
| 📬 **Boîtes** | Gmail, Outlook, Yahoo, iCloud, Orange, Free, SFR et toute boîte IMAP. Boîte unifiée, alias, dossiers favoris, conversations avec vos réponses. |
| ⏰ **Temps** | « Me le rappeler plus tard », envoi programmé, envoi annulable, retour en arrière après un archivage ou une suppression. |
| 🧹 **Ménage** | Qui remplit votre boîte, désabonnement en un clic, suppression groupée, règles de tri avec essai à blanc. |
| 🔍 **Recherche** | Dans tous les dossiers : `de:zoe avec:pj est:non-lu`, étiquettes, expressions régulières. |
| 🔐 **Chiffrement** | [OpenPGP et S/MIME](docs/chiffrement.md), clés échangées automatiquement, signatures vérifiées. |
| 🛡️ **Protection** | Alerte sur les liens trompeurs, les expéditeurs usurpés et ceux qui imitent un contact. |
| 🤖 **IA** | [Serveur MCP](docs/ia-mcp.md) : Claude ou une autre IA trie vos mails, avec les permissions que vous choisissez. Désactivé par défaut. |
| 📱 **Deux appareils** | Un fichier chiffré transporte comptes, règles et clés du PC au téléphone. |

La liste complète, face à Betterbird et Thunderbird : [comparaison](docs/betterbird.md).

## Installer

**Windows 10 ou 11.** Lancez le fichier `.exe` de la [dernière version](https://github.com/Zyko0w/pocketmail/releases/latest). L'installateur n'a pas de certificat Microsoft : si SmartScreen s'affiche, choisissez **Informations complémentaires**, puis **Exécuter quand même**.

**Android 8 ou plus.** Ouvrez le fichier `.apk` sur le téléphone et autorisez l'installation. Détails : [Android](docs/android.md).

Les versions suivantes sont proposées dans l'application, et ne s'installent qu'avec votre accord.

## Connecter un compte

| Service | Méthode |
| --- | --- |
| Gmail | [Mot de passe d'application](https://myaccount.google.com/apppasswords) (le plus simple), ou [connexion Google](docs/connexion-google.md) |
| Outlook, Hotmail, Microsoft 365 | [Connexion Microsoft](docs/connexion-microsoft.md), seule méthode acceptée par Microsoft |
| Yahoo, iCloud | Mot de passe d'application |
| Autres | Mot de passe habituel |

Envoi : 25 Mo de pièces jointes par message, parfois moins selon le fournisseur.

## Raccourcis clavier

| Touche | Action | Touche | Action |
| --- | --- | --- | --- |
| `J` `K` | parcourir | `R` `A` `F` | répondre, à tous, transférer |
| `E` | archiver | `C` | écrire |
| `Suppr` | supprimer | `Ctrl Entrée` | envoyer |
| `M` | déplacer | `/` | rechercher |
| `H` | me le rappeler | `Ctrl K` | aller à |
| `S` `U` | suivre, lu ou non lu | `Ctrl A` | tout sélectionner |
| `!` | indésirable | `Ctrl P` | imprimer |

Clic droit (appui long sur Android) sur un mail ou un dossier : toutes ses actions.

## Développer

```
core/       cœur commun en Rust : IMAP, SMTP, règles, chiffrement, MCP
windows/    application Windows (Tauri : src-tauri en Rust, ui en Svelte)
android/    application Android (Kotlin : app, et rust pour le lien avec le cœur)
docs/       guides
```

```sh
cd windows && npm ci
npm run tauri dev     # application
npm run dev           # interface seule, avec des données fictives : http://localhost:1430
npm test && npm run check

cargo test -p pocketmail-core                  # depuis la racine
cd android && ./gradlew :app:assembleRelease   # APK (SDK et NDK Android requis)
```

Tests contre un vrai serveur IMAP, GnuPG et OpenSSL, sous Linux :

```sh
sudo core/tests/dovecot.sh start /var/tmp/dovecot
POCKETMAIL_LIVE=1 cargo test -p pocketmail-core
```

## Documentation

[Android](docs/android.md) · [Chiffrement](docs/chiffrement.md) · [Sécurité](docs/securite.md) · [IA et MCP](docs/ia-mcp.md) · [Connexion Google](docs/connexion-google.md) · [Connexion Microsoft](docs/connexion-microsoft.md) · [Publier une version](docs/publier.md) · [Nouveautés](NOUVEAUTES.md)
