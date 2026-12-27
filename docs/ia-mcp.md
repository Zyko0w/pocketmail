# IA et MCP

*Réglages → IA* active l'accès et donne la configuration à copier dans Claude Desktop ou Claude Code. L'IA lance `pocketmail.exe --mcp`, qui fonctionne même si la fenêtre est fermée.

| Permission | Outils |
| --- | --- |
| Lire | `mail_list_accounts`, `mail_list_folders`, `mail_search`, `mail_read` |
| Trier | `mail_mark`, `mail_move`, `mail_create_folder` |
| Brouillons | `mail_create_draft` |
| Envoyer | `mail_send` |

- Les permissions sont relues à chaque appel : une coupure est immédiate.
- Le texte d'un message chiffré n'est jamais transmis.
- Un compte peut être rendu invisible à l'IA.
- Aucun outil n'efface définitivement ; au pire, un mail est dans la corbeille.
- **Le risque** : un mail peut contenir des instructions destinées à l'IA. Le contenu lui est présenté comme non fiable, mais aucune protection n'est parfaite. D'où « Brouillons seulement » plutôt que « Envoyer ».
- Les mails que l'IA lit partent chez son éditeur.
