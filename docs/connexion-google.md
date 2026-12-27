# Se connecter avec Google

Google demande que chaque application soit inscrite chez lui. L'inscription est gratuite et se fait une seule fois.

Sans rien inscrire, un [mot de passe d'application](https://myaccount.google.com/apppasswords) marche aussi.

## Pour votre propre boîte : le mode Personnel

Sans nom de domaine, sans validation et sans reconnexion régulière ([aide de Google](https://support.google.com/cloud/answer/15544987)). Seul le compte Google qui crée le projet peut s'y connecter.

1. Ouvrez la [page du mode Personnel](https://console.cloud.google.com/auth/overview/personal) avec le compte Gmail à lire.
2. Créez un nouveau projet : un projet existant ne peut pas être converti.
3. Choisissez **Application de bureau** (aussi pour Android), puis **Continuer**.
4. Copiez l'identifiant client et le code secret, que Google n'affiche qu'une fois.
5. Dans Pocket Mail, ajoutez votre adresse, choisissez **Google** et collez les deux valeurs. Elles suivent dans vos exports.

**Un deuxième Gmail ?** Refaites ces étapes, connecté avec cette autre adresse. Dans Pocket Mail, cochez **Utiliser un autre identifiant Google** avant de coller les valeurs.

## Pour tout le monde : une application publiée

Google exige alors une page d'accueil et une politique de confidentialité sur un domaine à vous ([conditions](https://support.google.com/cloud/answer/15549049)). Sans validation, il affiche un avertissement et limite l'application à 100 personnes. En mode « Test », la connexion est coupée tous les 7 jours.

1. Dans la [console Google Cloud](https://console.cloud.google.com/), choisissez le type **Externe** et remplissez **Branding**.
2. **Accès aux données** : ajoutez `https://mail.google.com/`.
3. **Audience** : **Publier l'application**.
4. **Clients** : créez un client **Application de bureau**.
5. Ajoutez les secrets GitHub `POCKETMAIL_GOOGLE_ID` et `POCKETMAIL_GOOGLE_SECRET`. Les prochaines versions affichent directement le bouton.

N'y mettez pas un identifiant du mode Personnel : il ne marcherait que pour vous.
