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

- **Notifications immédiates**, application fermée : le téléphone garde les connexions ouvertes. Acceptez la demande sur la batterie, sinon il coupe le réseau quand il reste immobile. Certaines marques (Xiaomi, Huawei, Oppo…) ont en plus leur propre réglage de démarrage automatique.
- **Notification permanente** : Android l'impose pendant ce temps. Pour la masquer : son bouton *Masquer*, ou Réglages → Masquer la notification permanente. Les mails continuent d'arriver.
- **Économiser la batterie** (Réglages) : relève toutes les 15 minutes environ, sans notification permanente.
- **Widget** des derniers mails non lus : Réglages → Ajouter le widget à l'accueil. Expéditeurs et objets sont alors visibles sur l'écran d'accueil.
- « Me le rappeler plus tard » fonctionne ; application fermée, le mail revient à la relève suivante. L'envoi programmé aussi, avec un retard possible de 15 minutes environ.
- Les règles, les étiquettes et l'accès des IA se configurent sur PC. Les règles importées s'appliquent aussi pendant la relève du téléphone.
- L'éditeur écrit du texte simple ; le message cité garde sa mise en forme. La signature peut porter un logo.

## Mettre à jour

L'application propose les nouvelles versions à l'ouverture. À la main : installez la nouvelle version par-dessus l'ancienne. Android l'accepte seulement si les deux sont signées avec **la même clé** : prenez l'APK dans les [versions publiées](https://github.com/Zyko0w/pocketmail/releases). Celui d'une construction de la page *Actions* porte une clé jetable et ne remplace pas une version publiée.

Pour publier vos propres versions, voir [le guide](publier.md).

Un téléphone très ancien (32 bits) demande un APK à part : `./gradlew -Pabis=armeabi-v7a :app:assembleRelease`.
