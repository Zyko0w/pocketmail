# Comparaison avec Betterbird et Thunderbird

Leur poids vient surtout du moteur Firefox complet et de la copie locale des mails avec son index. Pocket Mail utilise le WebView2 déjà présent dans Windows, interroge le serveur, et ne garde que les derniers mails, chiffrés et effacés d'eux-mêmes.

| Fonction | Pocket Mail |
| --- | --- |
| Multi-comptes, boîte unifiée, couleurs par compte, dossiers favoris | ✅ |
| Vue sur deux lignes, dispositions, densité, panneaux ajustables | ✅ |
| Conversations avec vos propres réponses | ✅ |
| Recherche avancée dans tous les dossiers, expressions régulières | ✅ faite par le serveur ; regex sur expéditeur et objet |
| Règles : expéditeur, objet, texte, taille, pièce jointe ; transfert ; essai à blanc | ✅ |
| Étiquettes personnalisées, modèles, alias, signatures | ✅ signatures avec logo |
| Plusieurs messages en rédaction, couleurs, images dans le texte | ✅ |
| Notifications (ouvrir, archiver, marquer lu), dossiers surveillés, pastille | ✅ |
| Envoi annulable, impression et PDF, client mail par défaut | ✅ |
| Déplacer d'un compte à l'autre | ✅ |
| Lecture hors ligne | ✅ derniers mails seulement, par choix |
| Envoi programmé, « me le rappeler plus tard » | ✅ |
| Annuler un archivage, un déplacement ou une suppression | ✅ |
| Ménage par expéditeur, désabonnement direct | ✅ |
| Liens sans pistage, alerte sur l'imitation d'un contact | ✅ |
| Chiffrement et signature OpenPGP et S/MIME, échange de clés automatique | ✅ objet chiffré avec OpenPGP, autorités S/MIME contrôlées, recherche dans les 100 derniers messages chiffrés |
| Confirmations de lecture, demandées et envoyées seulement si vous l'acceptez | ✅ |
| Tri par expéditeur, objet, taille ou date | ✅ sous Windows, sur les 1000 messages les plus récents |
| Mises à jour proposées dans l'application, PC et téléphone | ✅ |
| Tri par IA (MCP), export chiffré des comptes | ✅ |
| Invitations d'agenda affichées et ajoutées en un clic | ✅ |
| Agenda, carnet d'adresses synchronisé, flux RSS, groupes de discussion | ❌ |
| POP3, protocole Exchange | ❌ |
| Extensions, onglets | ❌ |
| Indésirables | filtre du serveur, pas de filtre local entraînable |

Les règles s'exécutent sur la boîte de réception. Règles, rappels et envois programmés demandent que l'application tourne, au moins près de l'horloge ; les échéances manquées sont traitées au démarrage.
