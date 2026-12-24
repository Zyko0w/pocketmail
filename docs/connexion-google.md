# Bouton « Se connecter avec Google »

Google exige que chaque application soit inscrite chez lui, comme l'a fait Thunderbird. L'inscription est gratuite et se fait **une seule fois** ; ensuite, un clic suffit sur tous vos appareils.

## 1. Inscrire Pocket Mail

1. Ouvrez la [console Google Cloud](https://console.cloud.google.com/) et créez un projet « Pocket Mail ».
2. Menu **Google Auth Platform** : type **Externe**, votre adresse comme contact.
3. **Accès aux données** : ajoutez le champ d'application `https://mail.google.com/`.
4. **Audience** : cliquez sur **Publier l'application**. En mode « Test », Google coupe la connexion tous les 7 jours.
5. **Clients** → **Créer un client** → type **Application de bureau** (aussi pour Android). Gardez l'identifiant et le code secret affichés.

## 2. L'intégrer à l'application

Dans le dépôt GitHub : *Settings → Secrets and variables → Actions → New repository secret*.

| Nom | Valeur |
| --- | --- |
| `POCKETMAIL_GOOGLE_ID` | l'identifiant client |
| `POCKETMAIL_GOOGLE_SECRET` | le code secret |

Puis *Actions → Build → Run workflow*. Les applications construites affichent directement le bouton.

Sans passer par GitHub, vous pouvez aussi coller ces deux valeurs dans la fenêtre d'ajout de compte. Elles suivent dans vos exports.

## À la connexion

Google signale une application « non validée » : c'est la vôtre. Cliquez sur *Paramètres avancés*, puis continuez. Cette validation officielle ne concerne que les applications distribuées au public.

Sans rien inscrire, un [mot de passe d'application](https://myaccount.google.com/apppasswords) marche aussi.
