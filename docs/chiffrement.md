# Messages chiffrés et signés

Un message **chiffré** n'est lisible que par vous et son destinataire : ni votre fournisseur de mail, ni le sien ne peuvent le lire. Un message **signé** reste lisible par tous, mais prouve qui l'a écrit et qu'il n'a pas été modifié.

## Commencer

1. *Réglages → Chiffrement* → **Créer une clé**.
2. **Sauvegarder** cette clé, et gardez le fichier avec son mot de passe. Perdue, elle rend illisibles tous les messages chiffrés reçus.
3. Écrivez à votre correspondant : votre clé publique part avec le message. S'il utilise Pocket Mail ou un logiciel compatible Autocrypt, il pourra vous répondre en chiffrant, et inversement.
4. Dans la rédaction, appuyez sur le **cadenas**.

Sans échange préalable, importez la clé de votre correspondant depuis un fichier, ou depuis la pièce jointe d'un de ses mails.

## Deux systèmes

| | OpenPGP | S/MIME |
| --- | --- | --- |
| Pour | particuliers, Thunderbird, Proton, GnuPG | entreprises, Outlook, Apple Mail |
| Clé | créée en un clic, gratuite | certificat `.p12` remis par une autorité |
| Échange | automatique (Autocrypt) | automatique, au premier message signé |

Pocket Mail choisit celui qui convient à tous les destinataires, OpenPGP d'abord.

## Ce que disent les bandeaux

- **Première fois que cette clé est vue** : normal pour un nouveau contact.
- **Nouvelle clé** : votre correspondant a changé de clé, ou quelqu'un se fait passer pour lui. Appelez-le avant d'accepter.
- **Signature vérifiée** : vous avez comparé l'empreinte avec lui, par *Contrôler*.
- **Signature fausse** : ne vous fiez pas à ce message.

## Limites

- L'objet, les adresses et la date restent lisibles par les serveurs.
- Pas de copie cachée dans un message chiffré : il la trahirait.
- La recherche dans le texte ne trouve pas les messages chiffrés : le serveur ne peut pas les lire.
- L'autorité qui a émis un certificat S/MIME est affichée, mais pas contrôlée, et les révocations ne sont pas consultées. Certificats RSA seulement pour les vôtres.
- Pas de recherche de clés sur Internet : elle révélerait à qui vous écrivez.
- Une IA connectée n'a jamais accès au texte d'un message chiffré.

## Où sont les clés

Vos clés privées sont dans le coffre du système (Windows ou Android). Elles suivent dans l'export chiffré *Changer d'appareil*. Retirer un compte ne les efface pas ; utilisez *Réglages → Chiffrement* avant.
