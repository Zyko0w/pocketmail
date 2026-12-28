# Sécurité

## Ce qui est écrit sur le PC

| Donnée | Emplacement |
| --- | --- |
| Comptes, réglages, règles | `%APPDATA%\PocketMail\config.json`, sans mot de passe |
| Mots de passe, jetons, clés de chiffrement privées | Gestionnaire d'identification de Windows |
| Derniers mails, liste des dossiers, correspondants | `%LOCALAPPDATA%\PocketMail\mails`, chiffrés, effacés d'eux-mêmes |
| Rappels et envois programmés | `config.json` : date, objet et identifiant du message ; le contenu reste sur le serveur |
| Pièce jointe ouverte par un autre logiciel | dossier temporaire, vidé au démarrage et à la fermeture |

### Les derniers mails

- **Chiffrement** : XChaCha20-Poly1305, clé aléatoire gardée dans le coffre du système. Les noms de fichiers ne révèlent ni adresse ni dossier.
- **Ménage** : toutes les heures et au démarrage. Un mail ni reçu ni relu depuis 7 jours part ; au-delà de 200 Mo, les plus anciens partent d'abord. Les messages de plus de 2 Mo ne sont pas gardés.
- **Mails reçus application fermée** : la réserve garde aussi le numéro du dernier mail relevé. Au démarrage, les règles trient ce qui est arrivé depuis. Sans réserve, ou après une absence plus longue que sa durée, elles ne s'appliquent qu'aux mails suivants.
- **À vous de choisir** : *Réglages → Général*, de « Jamais » (rien n'est écrit) à 30 jours. Un bouton efface tout de suite.
- Retirer un compte efface ses mails de l'appareil. La désinstallation efface tout.

WebView2 tourne en navigation privée. Windows peut toutefois écrire de la mémoire dans son fichier d'échange, comme pour tout programme.

## Défenses

- **Connexions** : TLS obligatoire, certificats vérifiés par Windows. Un serveur sans chiffrement est refusé.
- **Affichage** : HTML nettoyé en Rust, puis iframe sans aucun script et sans réseau. Images distantes seulement après accord, en HTTPS.
- **Interface** : elle n'a accès ni aux fichiers ni aux mots de passe. Elle ne désigne les pièces jointes que par identifiant.
- **Liens** : seuls `http` et `https` s'ouvrent ; alerte si le texte et la destination diffèrent. Les paramètres de pistage connus sont retirés.
- **Expéditeurs** : alerte si un inconnu porte le nom d'un de vos correspondants, ou un domaine à une lettre près.
- **Désabonnement direct** : HTTPS seulement, sans redirection, jamais vers une adresse du réseau local.
- **Pièces jointes** : nom neutralisé et marque « provenant d'Internet », pour que SmartScreen et Office s'en méfient. Seuls les documents courants s'ouvrent directement ; un programme doit d'abord être enregistré.
- **Messages chiffrés** : ouverts en mémoire seulement ; la réserve locale garde leur version chiffrée. Images distantes jamais chargées d'office, et jamais avec S/MIME, faute de contrôle d'intégrité. Seuls les messages chiffrés en entier sont ouverts.
- **Certificats S/MIME** : l'autorité est contrôlée par le système, ainsi que l'usage (courrier) et les dates. Un certificat d'autorité inconnue n'est jamais retenu sans votre accord. Demander s'il a été annulé est au choix, car l'autorité l'apprend.
- **Confirmations de lecture** : jamais envoyées d'elles-mêmes, et proposées seulement si la réponse part à une seule adresse.
- **Mises à jour** : cherchées sur GitHub au démarrage (désactivable), installées après accord. Windows vérifie leur signature, Android que la clé n'a pas changé.
- **Export** : Argon2id (64 Mio) et XChaCha20-Poly1305. Les jetons Google et Microsoft n'y figurent pas.
- **OAuth** : navigateur du système, PKCE et `state`, retour sur `localhost`.

## Sur Android

- **Mots de passe** : chiffrés en AES-256-GCM par une clé du Keystore Android, qui ne sort jamais de la puce de sécurité.
- **Mails** : même réserve chiffrée et plafonnée que sur PC, dans le stockage privé de l'application. Aucune sauvegarde de l'application dans le nuage.
- **Certificats** : vérifiés par Android. HTTP est interdit, sauf pour les listes de révocation signées des autorités.
- **Affichage** : même nettoyage en Rust, WebView sans script, sans cache, sans accès aux fichiers, sans réseau hors images autorisées.
- **Autorisations** : réseau, notifications, et reprise de la relève au démarrage, service permanent pour les notifications immédiates (connexion directe à vos boîtes, sans serveur intermédiaire). Ni contacts, ni stockage.
- **Écran verrouillé** : les notifications ne montrent ni expéditeur ni objet si vous masquez le contenu sensible dans Android.

## Limite

Les mots de passe sont protégés par votre session Windows : un logiciel malveillant qui tourne dans cette session pourrait les lire.

Dernier audit : [27 décembre 2026](audit-securite-2026-12-27.md).
