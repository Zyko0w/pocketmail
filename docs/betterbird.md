# Comparaison avec Betterbird et Thunderbird

Analyse des correctifs de Betterbird 153 et du fonctionnement de Thunderbird. Leur poids vient surtout du moteur Firefox complet et de la copie locale des mails avec son index. Pocket Mail n'a ni l'un ni l'autre : il utilise le WebView2 déjà présent dans Windows et interroge le serveur.

| Fonction | Pocket Mail |
| --- | --- |
| Multi-comptes, boîte unifiée, couleurs par compte | ✅ |
| Vue sur deux lignes, conversations, dispositions, densité | ✅ |
| Recherche avancée et par expression régulière | ✅ faite par le serveur ; regex sur expéditeur et objet |
| Règles de tri, étiquettes, alias, signatures | ✅ |
| Zone de notification, notifications, compteur de non-lus | ✅ |
| Envoi différé et annulable | ✅ |
| Désabonnement, source, export `.eml`, comptes en pause | ✅ |
| Tri par IA (MCP), export chiffré des comptes | ✅ en plus |
| Lecture hors ligne | ❌ incompatible avec « rien sur le PC » |
| Agenda, carnet d'adresses, flux RSS, groupes de discussion | ❌ |
| Chiffrement OpenPGP et S/MIME, POP3 | ❌ |
| Extensions, modèles, onglets, impression | ❌ |
| Indésirables | filtre du serveur, pas de filtre local entraînable |

Les règles s'exécutent sur la boîte de réception, tant que l'application tourne.
