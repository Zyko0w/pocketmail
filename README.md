<p align="center">
  <img src="docs/images/logo.png" width="120" alt="Logo Pocket Mail">
</p>

<h1 align="center">Pocket Mail</h1>

<p align="center">
  Le client mail léger pour Windows et Android.<br>
  Rapide, privé, sans publicité ni télémétrie.
</p>

<p align="center">
  <a href="https://github.com/Zyko0w/pocketmail/releases"><img src="docs/images/bouton-windows.png" width="190" alt="Télécharger pour Windows"></a>
  &nbsp;
  <a href="https://github.com/Zyko0w/pocketmail/releases"><img src="docs/images/bouton-android.png" width="190" alt="Télécharger pour Android"></a>
</p>

<p align="center">
  <a href="https://github.com/Zyko0w/pocketmail/releases">Toutes les versions</a> · <a href="NOUVEAUTES.md">Nouveautés</a> · <a href="#installer">Installer</a> · <a href="docs/securite.md">Sécurité</a>
</p>

<p align="center">
  <img src="docs/images/banniere.jpg" alt="Pocket Mail sur Windows et Android">
</p>

### Vos mails, pas des gigas

Vos mails restent sur le serveur. Seuls les derniers sont gardés sur l'appareil, chiffrés, pour s'ouvrir tout de suite et sans réseau. Ils s'effacent d'eux-mêmes.

### Toutes vos boîtes ensemble

Gmail, Outlook, Yahoo, iCloud, Orange, Free, SFR et toute adresse IMAP, dans une seule boîte de réception.

### Au bon moment

Notifications immédiates sur PC et téléphone, widget Android. Remettez un mail à plus tard, programmez un envoi, annulez un message parti trop vite.

<p align="center">
  <img src="docs/images/telephone.jpg" alt="Sur Android : liste, dossiers, conversation et ménage">
</p>

### Une boîte propre

Voyez qui remplit votre boîte, désabonnez-vous en un clic, supprimez en groupe. Les règles rangent le reste, et s'essaient sans risque.

### Vraiment privé

Chiffrement [OpenPGP et S/MIME](docs/chiffrement.md) avec échange de clés automatique. Images espionnes bloquées, liens débarrassés du pistage, alerte si quelqu'un imite un de vos contacts.

### Une IA, si vous voulez

Claude ou une autre IA peut trier vos mails, avec [les permissions que vous choisissez](docs/ia-mcp.md). Désactivé par défaut.

<p align="center">
  <img src="docs/images/pc.jpg" alt="Sur Windows : ménage par expéditeur et message chiffré">
</p>

## Installer

1. Ouvrez la page des [versions](https://github.com/Zyko0w/pocketmail/releases) et prenez la plus récente.
2. **Windows 10 ou 11** : lancez le fichier `.exe`. Si SmartScreen s'affiche, choisissez *Informations complémentaires*, puis *Exécuter quand même*.
3. **Android 8 ou plus** : ouvrez le fichier `.apk` et autorisez l'installation ([aide](docs/android.md)).

L'application propose ensuite elle-même les nouvelles versions.

## Connecter un compte

- **Gmail** : [mot de passe d'application](https://myaccount.google.com/apppasswords), ou [connexion Google](docs/connexion-google.md)
- **Outlook, Hotmail, Microsoft 365** : [connexion Microsoft](docs/connexion-microsoft.md)
- **Yahoo, iCloud** : mot de passe d'application
- **Les autres** : mot de passe habituel

<details>
<summary><b>Raccourcis clavier</b></summary>
<br>

| Touche | Action | Touche | Action |
| :---: | --- | :---: | --- |
| `J` `K` | parcourir | `R` | répondre |
| `E` | archiver | `A` | répondre à tous |
| `Suppr` | supprimer | `F` | transférer |
| `M` | déplacer | `C` | écrire |
| `H` | me le rappeler | `Ctrl Entrée` | envoyer |
| `S` | suivre | `/` | rechercher |
| `U` | lu ou non lu | `Ctrl K` | aller à |
| `!` | indésirable | `Ctrl P` | imprimer |

</details>

<details>
<summary><b>Développer</b></summary>
<br>

| Dossier | Contenu |
| --- | --- |
| `core/` | cœur commun en Rust : IMAP, SMTP, règles, chiffrement, MCP |
| `windows/` | application Windows : Tauri et Svelte |
| `android/` | application Android : Kotlin et Jetpack Compose |

```sh
cd windows && npm ci
npm run tauri dev     # application
npm run dev           # interface seule, données fictives : http://localhost:1430
npm test && npm run check
```

```sh
cargo test -p pocketmail-core                  # depuis la racine
cd android && ./gradlew :app:assembleRelease   # APK (SDK et NDK Android requis)
```

Tests contre un vrai serveur IMAP, GnuPG et OpenSSL, sous Linux :

```sh
sudo core/tests/dovecot.sh start /var/tmp/dovecot
POCKETMAIL_LIVE=1 cargo test -p pocketmail-core
```

[Publier une version](docs/publier.md) · [Comparaison avec Betterbird](docs/betterbird.md)

</details>
