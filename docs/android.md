# Pocket Mail sur Android

Écrit en Kotlin (Jetpack Compose), avec le même cœur Rust que la version Windows. Android 8 ou plus récent.

## Installer

1. Copiez `PocketMail.apk` sur le téléphone et ouvrez-le.
2. Android demande d'autoriser l'installation depuis cette source : acceptez pour cette application seulement.
3. Play Protect peut signaler un développeur inconnu, car l'application ne vient pas du Play Store.

## Récupérer ses comptes du PC

1. Sur PC : Réglages → Changer d’appareil → choisissez un mot de passe → **Me l’envoyer par mail**.
2. Sur le téléphone, enregistrez la pièce jointe depuis votre messagerie actuelle.
3. Dans Pocket Mail : **Importer depuis mon PC**, tapez le mot de passe, choisissez le fichier.

Les comptes Google et Microsoft connectés par le navigateur demandent une nouvelle validation.

## Différences avec le PC

- Relève toutes les 15 minutes environ quand l'application est fermée (Android peut espacer davantage), immédiate quand elle est ouverte. L'option **Notifications immédiates** (Réglages) garde les connexions ouvertes : Android affiche alors une notification discrète en permanence. Acceptez la demande sur la batterie, sinon le téléphone coupe le réseau quand il reste immobile. Certaines marques (Xiaomi, Huawei, Oppo…) ont en plus leur propre réglage de démarrage automatique.
- **Widget** des derniers mails non lus : Réglages → Ajouter le widget à l'accueil. Expéditeurs et objets sont alors visibles sur l'écran d'accueil.
- « Me le rappeler plus tard » fonctionne ; application fermée, le mail revient à la relève suivante. L'envoi programmé aussi, avec un retard possible de 15 minutes environ.
- Les règles, les étiquettes et l'accès des IA se configurent sur PC. Les règles importées s'appliquent aussi pendant la relève du téléphone.
- L'éditeur écrit du texte simple ; le message cité garde sa mise en forme. La signature peut porter un logo.

## Mettre à jour

L'application propose les nouvelles versions à l'ouverture. À la main : installez la nouvelle version par-dessus l'ancienne. Android l'accepte seulement si les deux sont signées avec **la même clé**. Pour que GitHub signe avec la vôtre, ajoutez deux secrets au dépôt (Settings → Secrets and variables → Actions) :

- `POCKETMAIL_KEYSTORE_BASE64` : le contenu de `pocketmail.jks` en base64
  (PowerShell : `[Convert]::ToBase64String([IO.File]::ReadAllBytes("pocketmail.jks")) | Set-Clipboard`) ;
- `POCKETMAIL_KEYSTORE_PASSWORD` : son mot de passe.

Sans ces secrets, l'APK de GitHub porte une clé jetable : il faut désinstaller l'ancienne version avant d'installer la nouvelle. Ne mettez jamais la clé dans le dépôt.

Un téléphone très ancien (32 bits) demande un APK à part : `./gradlew -Pabis=armeabi-v7a :app:assembleRelease`.
