# Audit de sécurité du 27 décembre 2026

Version examinée : 0.3.0. Corrections : 0.3.1.

**Méthode** : lecture du code sensible, puis attaques réelles contre le cœur. Listes de contrôle de [Claude-BugHunter](https://github.com/elementalsouls/Claude-BugHunter), et guides `sharp-edges` et `rust-best-practices`. Une piste n'est retenue que si elle est démontrée ou si le défaut se lit directement dans le code.

## Corrigé

| Gravité | Défaut | Correction |
| --- | --- | --- |
| Élevée | Une réponse du serveur aux parenthèses très imbriquées épuisait la pile et **fermait l'application**. Cette structure reflète celle d'un mail reçu. Démontré. | Filtre devant l'analyseur : au-delà de 60 niveaux ou d'un bloc de 300 Mo, seule la demande échoue. |
| Moyenne | Un mail rempli de `&` **figeait la lecture** : 4 s pour 0,5 Mo, et quatre fois plus à chaque doublement. Démontré. | Nombre d'entités plafonné, bien au-dessus d'un vrai mail. |
| Moyenne | Les **clés de signature** des mises à jour étaient visibles pendant la construction, donc de toutes les dépendances. | Signature dans une étape à part, qui ne compile rien. Une clé inattendue bloque la publication. |
| Faible | Un jeton Google ou Microsoft pouvait partir vers un autre serveur si on faisait saisir une mauvaise adresse. | Jetons réservés aux serveurs de Google et de Microsoft. |
| Faible | Android : une autre application pouvait faire afficher un expéditeur et un objet inventés. | Un secret propre à l'installation protège les notifications et le widget. |
| Faible | Des mails en masse pouvaient remplir la configuration de clés de chiffrement. | Nombre et taille plafonnés. |
| Faible | `quick-xml` : deux failles connues (RUSTSEC-2026-0194 et 0195). | Mise à jour, réponses du réseau plafonnées. |

## Essayé sans succès

- Scripts, formulaires, cadres et chargements cachés dans un mail : 14 attaques, toutes neutralisées.
- Ajout d'en-têtes ou de destinataires par un nom, un objet ou un nom de fichier reçu.
- 6 000 mails et 9 000 messages chiffrés ou signés abîmés au hasard, imbrications de 20 000 niveaux.
- Neuf réponses de serveur piégées.
- Pistage par résolution DNS des liens : le moteur ne le fait pas.
- Fuite d'un message chiffré par une image (« EFAIL ») : messages sans contrôle d'intégrité refusés en OpenPGP, images interdites en S/MIME.
- Accès de l'IA : comptes masqués et permissions vérifiés à chaque appel, messages chiffrés refusés.

Ces attaques sont devenues des tests, rejoués à chaque modification (`core/tests/hostile.rs`, `core/tests/server.rs`). Les failles connues des dépendances aussi.

## Limites

- Pas d'essai sur un vrai téléphone ni un vrai Windows, ni avec de vrais comptes Google et Microsoft.
- Cet audit ne remplace pas celui d'un cabinet indépendant.
- `zbus` a une faille connue (RUSTSEC-2026-0724), mais ne sert que sous Linux : absent des applications publiées.
- La clé d'un correspondant est retenue à son premier message. Pour un échange sensible, comparez l'empreinte de vive voix.
