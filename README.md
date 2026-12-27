# Pocket Mail

Client mail pour Windows et Android, léger et rapide, avec un cœur commun en Rust. Toutes vos boîtes au même endroit, **sans entasser vos mails sur l’appareil**.

- **Gmail, Outlook, Yahoo, iCloud, Orange, Free, SFR…** et toute boîte IMAP. Serveurs trouvés automatiquement.
- **Jamais des gigas de mails** : ils restent sur le serveur. Seuls les derniers sont gardés sur l’appareil, chiffrés, pour les relire tout de suite et sans réseau ; ils s’effacent d’eux-mêmes (7 jours et 200 Mo par défaut, réglable jusqu’à « jamais »).
- **Boîte unifiée**, conversations, recherche (`de:zoe avec:pj est:non-lu`, expressions régulières), étiquettes, règles de tri, brouillons sur le serveur, annulation d'envoi, notifications, zone de notification.
- **Votre temps** : « me le rappeler plus tard », envoi programmé, annulation d'un archivage ou d'une suppression.
- **Ménage** : qui remplit votre boîte, désabonnement en un clic, suppression groupée.
- **IA** : serveur MCP intégré pour que Claude (ou une autre IA) trie vos mails, avec des permissions que vous choisissez. Désactivé par défaut.
- **Changer d’appareil** : un fichier chiffré à importer, que l’application peut vous envoyer par mail.
- **Chiffrement** : [OpenPGP et S/MIME](docs/chiffrement.md), avec échange de clés automatique.
- **Vie privée** : images distantes bloquées, mails affichés sans aucun script, alerte sur les liens trompeurs, les expéditeurs usurpés et ceux qui imitent un contact, liens débarrassés du pistage. Aucune télémétrie.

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

Pièces jointes : 25 Mo au total par message envoyé, parfois moins selon le fournisseur ; aucune limite propre à Pocket Mail en réception.

## Raccourcis

Clic droit sur un mail ou un dossier (appui long sur Android) : toutes ses actions.

`Ctrl K` aller à · `Ctrl A` tout sélectionner · `J`/`K` parcourir · `E` archiver · `M` déplacer · `H` plus tard · `Ctrl P` imprimer · `Suppr` supprimer · `S` suivre · `U` lu/non lu · `!` indésirable · `R` répondre · `A` à tous · `F` transférer · `C` écrire · `Ctrl Entrée` envoyer · `/` rechercher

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

Le cœur ne dépend d'aucune interface. Tests contre un vrai serveur IMAP, sous Linux :

```sh
sudo core/tests/dovecot.sh start /var/tmp/dovecot
POCKETMAIL_LIVE=1 cargo test -p pocketmail-core --test live
```

Voir aussi : [Android](docs/android.md) · [Chiffrement](docs/chiffrement.md) · [IA et MCP](docs/ia-mcp.md) · [Sécurité](docs/securite.md) · [Comparaison avec Betterbird](docs/betterbird.md)
