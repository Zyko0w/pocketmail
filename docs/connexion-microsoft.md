# Se connecter avec Microsoft

Outlook.com et Microsoft 365 refusent les mots de passe pour IMAP. Il faut un identifiant d'application, à créer une seule fois.

1. Ouvrez les [inscriptions d'applications](https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade) de Microsoft Entra. Un compte personnel peut devoir créer d'abord un compte Azure gratuit.
2. **Nouvelle inscription**, nom « Pocket Mail », types de comptes : **tout annuaire et comptes Microsoft personnels**.
3. URI de redirection : plateforme **Client public/natif (mobile et bureau)**, valeur `http://localhost`.
4. Ajoutez l'**ID d'application (client)** aux secrets GitHub du dépôt sous le nom `POCKETMAIL_MICROSOFT_ID` puis relancez le build, ou collez-le dans Pocket Mail. Aucun code secret n'est nécessaire.

Sur Outlook.com, vérifiez aussi que l'accès IMAP est autorisé : *Paramètres → Courrier → Transfert et IMAP*. Dans une entreprise, l'administrateur peut devoir approuver l'application.
