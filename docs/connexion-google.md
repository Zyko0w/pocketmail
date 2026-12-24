# Se connecter avec Google

**Plus simple : un [mot de passe d'application](https://myaccount.google.com/apppasswords).** Il suffit d'avoir activé la validation en deux étapes. Suivez ce guide seulement si vous préférez le bouton « Se connecter avec Google ».

Google exige que chaque application ait un identifiant. À faire une seule fois :

1. Ouvrez la [console Google Cloud](https://console.cloud.google.com/) et créez un projet « Pocket Mail ».
2. Menu **Google Auth Platform** : type **Externe**, votre adresse comme contact.
3. **Accès aux données** : ajoutez le champ d'application `https://mail.google.com/`.
4. **Audience** : cliquez sur **Publier l'application**. En mode « Test », Google coupe la connexion tous les 7 jours.
5. **Clients** → **Créer un client** → type **Application de bureau**.
6. Copiez l'identifiant et le code secret dans Pocket Mail.

À la connexion, Google signale une application « non validée » : c'est la vôtre. Cliquez sur *Paramètres avancés* puis continuez.
