# Pocket Mail

Client mail pour Windows et Android, léger et rapide, avec un cœur commun en Rust. Toutes vos boîtes au même endroit, **sans copier aucun mail sur l’appareil**.

- **Gmail, Outlook, Yahoo, iCloud, Orange, Free, SFR…** et toute boîte IMAP. Serveurs trouvés automatiquement.
- **Rien sur le disque** : les mails viennent du serveur et restent dans un cache en mémoire vive, vidé à la fermeture. Seuls sont enregistrés les comptes et réglages ; les mots de passe vont dans le coffre du système (Windows ou Android).
- **Boîte unifiée**, conversations, recherche (`de:zoe avec:pj est:non-lu`, expressions régulières), étiquettes, règles de tri, brouillons sur le serveur, annulation d'envoi, notifications, zone de notification.
- **IA** : serveur MCP intégré pour que Claude (ou une autre IA) trie vos mails, avec des permissions que vous choisissez. Désactivé par défaut.
- **Changer d’appareil** : un fichier chiffré à importer, que l’application peut vous envoyer par mail.
- **Vie privée** : images distantes bloquées, mails affichés sans aucun script, alerte sur les liens trompeurs et les expéditeurs usurpés. Aucune télémétrie.

## Installer

Onglet **Actions** du dépôt → dernier *Build* réussi → `PocketMail-Windows` ou `PocketMail-Android`.

L'installateur Windows n'est pas signé : Windows affiche « Éditeur inconnu ». Pour le téléphone, voir [Android](docs/android.md).

## Connecter un compte

| Service | Méthode |
| --- | --- |
| Gmail | [Mot de passe d'application](https://myaccount.google.com/apppasswords) (le plus simple), ou [connexion Google](docs/connexion-google.md) |
| Outlook, Hotmail, Microsoft 365 | [Connexion Microsoft](docs/connexion-microsoft.md), seule méthode acceptée par Microsoft |
| Yahoo, iCloud | Mot de passe d'application |
| Autres | Mot de passe habituel |

## Raccourcis

`Ctrl K` aller à · `J`/`K` parcourir · `E` archiver · `M` déplacer · `Suppr` supprimer · `S` suivre · `U` lu/non lu · `!` indésirable · `R` répondre · `A` à tous · `F` transférer · `C` écrire · `Ctrl Entrée` envoyer · `/` rechercher

## Développer

```sh
npm ci
npm run tauri dev     # application
npm run dev           # interface seule, avec des données fictives : http://localhost:1430
npm test && npm run check
cargo test -p pocketmail-core
cd android && ./gradlew :app:assembleRelease   # APK (SDK et NDK Android requis)
```

Le cœur (`crates/core`) ne dépend d'aucune interface : `src-tauri` et `ui` font l'application Windows, `crates/android` et `android` celle du téléphone. Tests contre un vrai serveur IMAP, sous Linux :

```sh
sudo crates/core/tests/dovecot.sh start /var/tmp/dovecot
POCKETMAIL_LIVE=1 cargo test -p pocketmail-core --test live
```

Voir aussi : [Android](docs/android.md) · [IA et MCP](docs/ia-mcp.md) · [Sécurité](docs/securite.md) · [Comparaison avec Betterbird](docs/betterbird.md)
