# Sécurité

## Ce qui est écrit sur le PC

| Donnée | Emplacement |
| --- | --- |
| Comptes, réglages, règles | `%APPDATA%\PocketMail\config.json`, sans mot de passe |
| Mots de passe et jetons | Gestionnaire d'identification de Windows |
| Mails, brouillons, pièces jointes | nulle part, sauf fichier que vous enregistrez vous-même |

WebView2 tourne en navigation privée. Windows peut toutefois écrire de la mémoire dans son fichier d'échange, comme pour tout programme.

## Défenses

- **Connexions** : TLS obligatoire, certificats vérifiés par Windows. Un serveur sans chiffrement est refusé.
- **Affichage** : HTML nettoyé en Rust, puis iframe sans aucun script et sans réseau. Images distantes seulement après accord, en HTTPS.
- **Interface** : elle n'a accès ni aux fichiers ni aux mots de passe. Elle ne désigne les pièces jointes que par identifiant.
- **Liens** : seuls `http` et `https` s'ouvrent ; alerte si le texte et la destination diffèrent.
- **Pièces jointes** : nom neutralisé et marque « provenant d'Internet », pour que SmartScreen et Office s'en méfient.
- **Export** : Argon2id (64 Mio) et XChaCha20-Poly1305. Les jetons Google et Microsoft n'y figurent pas.
- **OAuth** : navigateur du système, PKCE et `state`, retour sur `localhost`.

## Sur Android

- **Mots de passe** : chiffrés en AES-256-GCM par une clé du Keystore Android, qui ne sort jamais de la puce de sécurité.
- **Mails** : en mémoire seulement. Aucune sauvegarde de l'application dans le nuage.
- **Certificats** : vérifiés par Android. HTTP est interdit, sauf pour les listes de révocation signées des autorités.
- **Affichage** : même nettoyage en Rust, WebView sans script, sans cache, sans accès aux fichiers, sans réseau hors images autorisées.
- **Autorisations** : réseau, notifications, et reprise de la relève au démarrage. Ni contacts, ni stockage.
- **Écran verrouillé** : les notifications ne montrent ni expéditeur ni objet si vous masquez le contenu sensible dans Android.

## Limite

Les mots de passe sont protégés par votre session Windows : un logiciel malveillant qui tourne dans cette session pourrait les lire.
