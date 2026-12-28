//! Clés de chiffrement : les nôtres, dans le coffre, et celles des correspondants.
//!
//! Tout est fait pour ne rien demander : la clé d'un correspondant est retenue dès son premier
//! message signé, ou s'il l'offre (`Autocrypt`). Un changement ultérieur n'est jamais accepté en
//! silence.

use std::collections::BTreeSet;

use base64::{Engine, prelude::BASE64_STANDARD};
use pgp::composed::SignedPublicKey;

use crate::{
    Error, MailService, Result,
    compose::{Built, Draft},
    crypto::{self, KeyInfo, Keyring, Lock, pgp as openpgp, smime},
    mime::{self, Loaded},
    model::*,
    service::new_id,
};

const PGP: &str = "pgp:";
const SMIME: &str = "smime:";
const MAX_KEYS: usize = 5_000;
/// Clés retenues sans rien demander : des mails en masse ne doivent pas gonfler la configuration.
const MAX_LEARNED: usize = 1_000;
const MAX_KEY_SIZE: usize = 128 << 10;

pub(crate) fn is_own_key(name: &str) -> bool {
    name.starts_with(PGP) || name.starts_with(SMIME)
}

fn vault(scheme: Scheme, email: &str) -> String {
    let prefix = match scheme {
        Scheme::Pgp => PGP,
        Scheme::Smime => SMIME,
    };
    format!("{prefix}{}", email.to_lowercase())
}

fn describe(email: &str, i: KeyInfo) -> OwnKey {
    OwnKey {
        email: email.into(),
        scheme: i.scheme,
        fingerprint: i.fingerprint,
        issuer: i.issuer,
        expires: i.expires,
    }
}

impl MailService {
    /// Adresses qui peuvent avoir une clé : comptes et alias.
    fn own_addresses(&self) -> BTreeSet<String> {
        self.config
            .get()
            .accounts
            .into_iter()
            .flat_map(|a| std::iter::once(a.email).chain(a.aliases))
            .map(|e| e.to_lowercase())
            .collect()
    }

    /// Vrai si l'on a de quoi ouvrir un message chiffré.
    pub(crate) fn can_open(&self) -> bool {
        self.own_key_names()
            .iter()
            .any(|n| self.secrets.get(n).is_ok_and(|k| k.is_some()))
    }

    pub(crate) fn own_key_names(&self) -> Vec<String> {
        self.own_addresses()
            .iter()
            .flat_map(|e| [vault(Scheme::Pgp, e), vault(Scheme::Smime, e)])
            .collect()
    }

    fn own_pgp(&self, email: &str) -> Result<Option<pgp::composed::SignedSecretKey>> {
        self.secrets
            .get(&vault(Scheme::Pgp, email))?
            .map(|t| openpgp::secret(&t))
            .transpose()
    }

    fn own_smime(&self, email: &str) -> Result<Option<smime::Identity>> {
        Ok(self
            .secrets
            .get(&vault(Scheme::Smime, email))?
            .and_then(|t| serde_json::from_str(&t).ok()))
    }

    pub fn own_keys(&self) -> Result<Vec<OwnKey>> {
        let mut out = vec![];
        for e in self.own_addresses() {
            if let Some(k) = self.own_pgp(&e)? {
                out.push(describe(&e, openpgp::info(&k.to_public_key())));
            }
            if let Some(k) = self.own_smime(&e)? {
                out.push(describe(&e, smime::info(&k.certificate()?)?));
            }
        }
        Ok(out)
    }

    fn check_own(&self, email: &str) -> Result<String> {
        let email = email.trim().to_lowercase();
        if !self.own_addresses().contains(&email) {
            return Err(Error::invalid("Cette adresse n'est pas l'une des vôtres."));
        }
        Ok(email)
    }

    /// Crée une clé OpenPGP. Refuse d'en écraser une : les anciens messages seraient perdus.
    pub fn create_key(&self, email: &str) -> Result<OwnKey> {
        let email = self.check_own(email)?;
        self.refuse_existing(Scheme::Pgp, &email)?;
        let accounts = self.config.get().accounts;
        let mine = |a: &&Account| {
            a.email.eq_ignore_ascii_case(&email)
                || a.aliases.iter().any(|x| x.eq_ignore_ascii_case(&email))
        };
        let name = accounts.iter().find(mine).map(|a| a.name.clone());
        let text = openpgp::generate(&name.unwrap_or_default(), &email)?;
        self.keep_own(Scheme::Pgp, &email, &text)?;
        Ok(describe(
            &email,
            openpgp::info(&openpgp::secret(&text)?.to_public_key()),
        ))
    }

    fn refuse_existing(&self, scheme: Scheme, email: &str) -> Result<()> {
        if self.secrets.get(&vault(scheme, email))?.is_some() {
            return Err(Error::invalid(
                "Cette adresse a déjà une clé. Exportez-la puis retirez-la avant de la remplacer.",
            ));
        }
        Ok(())
    }

    fn keep_own(&self, scheme: Scheme, email: &str, text: &str) -> Result<()> {
        self.secrets.set(&vault(scheme, email), text)?;
        self.forget_bodies();
        Ok(())
    }

    /// Importe une clé privée OpenPGP ou un certificat `.p12`, reconnu à son contenu.
    pub fn import_own_key(&self, email: &str, data: &[u8], password: &str) -> Result<OwnKey> {
        let email = self.check_own(email)?;
        let text = String::from_utf8_lossy(&data[..data.len().min(200)]).into_owned();
        // Un fichier PKCS#12 commence par une séquence ASN.1.
        let (scheme, info, stored) = if data.first() == Some(&0x30) && !text.contains("BEGIN PGP") {
            let id = smime::Identity::import(data, password)?;
            let info = smime::info(&id.certificate()?)?;
            let text = serde_json::to_string(&id).map_err(|e| Error::invalid(e.to_string()))?;
            (Scheme::Smime, info, text)
        } else {
            let text = openpgp::import_secret(data, password)?;
            let info = openpgp::info(&openpgp::secret(&text)?.to_public_key());
            (Scheme::Pgp, info, text)
        };
        if !info.emails.contains(&email) {
            return Err(Error::invalid(format!(
                "Cette clé est au nom de {}, pas de {email}.",
                info.emails.join(", ")
            )));
        }
        self.refuse_existing(scheme, &email)?;
        self.keep_own(scheme, &email, &stored)?;
        Ok(describe(&email, info))
    }

    /// Clé publique à donner, ou clé privée OpenPGP protégée par `password` à mettre à l'abri.
    pub fn export_own_key(
        &self,
        email: &str,
        scheme: Scheme,
        password: Option<&str>,
    ) -> Result<Vec<u8>> {
        let missing = || Error::NotFound("cette clé".into());
        match scheme {
            Scheme::Pgp => {
                let name = vault(Scheme::Pgp, email);
                let text = self.secrets.get(&name)?.ok_or_else(missing)?;
                match password {
                    None => openpgp::public_text(&openpgp::secret(&text)?.to_public_key()),
                    Some(p) if p.chars().count() < crate::backup::MIN_PASSWORD => {
                        Err(Error::invalid(format!(
                            "Choisissez un mot de passe d'au moins {} caractères.",
                            crate::backup::MIN_PASSWORD
                        )))
                    }
                    Some(p) => openpgp::export_secret(&text, p),
                }
                .map(String::into_bytes)
            }
            Scheme::Smime if password.is_none() => {
                self.own_smime(email)?.ok_or_else(missing)?.certificate()
            }
            Scheme::Smime => Err(Error::invalid(
                "Gardez le fichier .p12 d'origine : c'est votre sauvegarde.",
            )),
        }
    }

    pub fn remove_own_key(&self, email: &str, scheme: Scheme) -> Result<()> {
        self.secrets.delete(&vault(scheme, email))?;
        self.forget_bodies();
        Ok(())
    }

    // ---- Correspondants ----------------------------------------------------------------

    /// Ajoute une clé publique ou un certificat. Renvoie les adresses concernées.
    pub fn import_contact_key(&self, data: &[u8]) -> Result<Vec<String>> {
        let text = String::from_utf8_lossy(&data[..data.len().min(4096)]).into_owned();
        if text.contains("PRIVATE KEY") {
            return Err(Error::invalid(
                "Ce fichier est une clé privée. Ne l'acceptez jamais d'un correspondant.",
            ));
        }
        let (info, stored) = if data.first() == Some(&0x30) || text.contains("BEGIN CERTIFICATE") {
            let der = smime::read_certificate(data)?;
            (smime::info(&der)?, BASE64_STANDARD.encode(der))
        } else {
            let key = openpgp::public(data)?;
            (openpgp::info(&key), openpgp::public_text(&key)?)
        };
        if info.emails.is_empty() {
            return Err(Error::invalid("Cette clé ne porte aucune adresse mail."));
        }
        if info.revoked || !info.can_encrypt {
            return Err(Error::invalid(
                "Cette clé est expirée, révoquée, ou ne sert pas à chiffrer.",
            ));
        }
        for e in &info.emails {
            self.save_contact(crypto::contact(&info, e, stored.clone()))?;
        }
        Ok(info.emails)
    }

    fn save_contact(&self, k: ContactKey) -> Result<()> {
        self.config.update(|c| {
            c.keys
                .retain(|x| x.email != k.email || x.scheme != k.scheme);
            if c.keys.len() >= MAX_KEYS {
                c.keys.remove(0);
            }
            c.keys.push(k);
            Ok(())
        })?;
        self.forget_bodies();
        Ok(())
    }

    /// Accepte la nouvelle clé d'un correspondant, présentée par ce message.
    pub async fn accept_key(&self, m: &MsgRef) -> Result<()> {
        let raw = self.raw(m).await?;
        let none = || Error::NotFound("aucune clé dans ce message".into());
        // Expéditeur du message qui porte la clé, et non celui qu'annonce la liste.
        let from = crypto::sender(&raw);
        let ring = self.keyring()?;
        let found = match crypto::open(&raw, &ring, &[], &[]) {
            Some(o) => o.found,
            None => crypto::offered(&raw),
        };
        let (info, data) = found.ok_or_else(none)?;
        self.save_contact(crypto::contact(&info, &from, data))
    }

    pub fn verify_contact_key(&self, email: &str, scheme: Scheme, on: bool) -> Result<()> {
        self.config.update(|c| {
            let k = c
                .keys
                .iter_mut()
                .find(|k| k.email == email && k.scheme == scheme);
            k.ok_or_else(|| Error::NotFound("cette clé".into()))?
                .verified = on;
            Ok(())
        })?;
        self.forget_bodies();
        Ok(())
    }

    pub fn remove_contact_key(&self, email: &str, scheme: Scheme) -> Result<()> {
        self.config.update(|c| {
            c.keys.retain(|k| k.email != email || k.scheme != scheme);
            Ok(())
        })?;
        self.forget_bodies();
        Ok(())
    }

    // ---- Lecture -----------------------------------------------------------------------

    fn keyring(&self) -> Result<Keyring> {
        let mut ring = Keyring::default();
        for e in self.own_addresses() {
            ring.pgp.extend(self.own_pgp(&e)?);
            ring.smime.extend(self.own_smime(&e)?);
        }
        let known = self.config.get().keys;
        ring.pgp_known = known
            .iter()
            .filter(|k| k.scheme == Scheme::Pgp)
            .filter_map(|k| openpgp::public(k.data.as_bytes()).ok())
            .collect();
        ring.issuers = self.issuers.clone();
        ring.online = self.config.get().settings.check_revocation;
        Ok(ring)
    }

    /// Ouvre un message chiffré ou signé. Un message ordinaire ressort tel quel.
    pub(crate) async fn unlock(&self, l: Loaded) -> Loaded {
        let Some(raw) = l.raw() else { return l };
        if !crypto::concerns(raw) {
            // Clé offerte par un message ordinaire : retenue sans rien afficher.
            if let Some(found) = crypto::offered(raw) {
                self.learn_key(&l, found);
            }
            return l;
        }
        let Ok(ring) = self.keyring() else { return l };
        let known = self.config.get().keys;
        let own: Vec<String> = ring
            .pgp
            .iter()
            .map(|k| openpgp::info(&k.to_public_key()).fingerprint)
            .chain(
                ring.smime
                    .iter()
                    .filter_map(|i| Some(smime::info(&i.certificate().ok()?).ok()?.fingerprint)),
            )
            .collect();
        let bytes = raw.to_vec();
        // Calcul lourd pour les clés RSA : hors des fils qui servent le réseau.
        let opened =
            tokio::task::spawn_blocking(move || crypto::open(&bytes, &ring, &known, &own)).await;
        let Ok(Some(o)) = opened else { return l };
        // Autorité inconnue : n'importe qui a pu fabriquer ce certificat. À l'utilisateur de décider.
        if let Some(found) = o.found
            && o.security.authority != Authority::Unknown
        {
            self.learn_key(&l, found);
        }
        let mut out = match o.raw.and_then(|r| mime::full(l.row.clone(), r)) {
            Some(open) => open,
            None => l,
        };
        out.security = Some(o.security);
        out
    }

    /// Retient la clé d'un correspondant à la première rencontre, jamais ensuite.
    fn learn_key(&self, l: &Loaded, (info, data): (KeyInfo, String)) {
        let from = l.row.from.email.to_lowercase();
        let ours = self.own_addresses().contains(&from);
        // Expéditeur usurpé : la clé serait celle de l'imposteur.
        if ours || l.forged() || !info.can_encrypt || info.revoked || data.len() > MAX_KEY_SIZE {
            return;
        }
        let known = self.config.get().keys;
        if known.len() >= MAX_LEARNED
            || known
                .iter()
                .any(|k| k.email == from && k.scheme == info.scheme)
        {
            return;
        }
        let k = crypto::contact(&info, &from, data);
        let _ = self.config.update(|c| {
            c.keys.push(k);
            Ok(())
        });
    }

    // ---- Envoi -------------------------------------------------------------------------

    fn sender<'a>(account: &'a Account, d: &'a Draft) -> &'a str {
        if d.from.is_empty() {
            &account.email
        } else {
            &d.from
        }
    }

    fn known_for(&self, scheme: Scheme, email: &str) -> Option<ContactKey> {
        let now = crate::later::now();
        self.config.get().keys.into_iter().find(|k| {
            k.scheme == scheme
                && k.email.eq_ignore_ascii_case(email)
                && k.expires.is_none_or(|e| e > now)
        })
    }

    /// Ce que l'on peut faire pour ces destinataires, et qui n'a pas de clé.
    pub fn possible(&self, from: &str, to: &[String]) -> Result<Possible> {
        let have = [
            (
                Scheme::Pgp,
                self.secrets.get(&vault(Scheme::Pgp, from))?.is_some(),
            ),
            (
                Scheme::Smime,
                self.secrets.get(&vault(Scheme::Smime, from))?.is_some(),
            ),
        ];
        let mut best: Option<(Scheme, Vec<String>)> = None;
        for (scheme, _) in have.iter().filter(|h| h.1) {
            let missing: Vec<String> = to
                .iter()
                .filter(|e| {
                    !self.own_addresses().contains(&e.to_lowercase())
                        || !e.eq_ignore_ascii_case(from)
                })
                .filter(|e| self.recipient(*scheme, e).is_none())
                .cloned()
                .collect();
            if best.as_ref().is_none_or(|b| missing.len() < b.1.len()) {
                best = Some((*scheme, missing));
            }
        }
        Ok(match best {
            None => Possible::default(),
            Some((scheme, missing)) => Possible {
                sign: true,
                scheme: Some(scheme),
                encrypt: missing.is_empty() && !to.is_empty(),
                missing,
            },
        })
    }

    /// Clé d'un destinataire, qui peut être l'une de nos propres adresses.
    fn recipient(&self, scheme: Scheme, email: &str) -> Option<Vec<u8>> {
        match scheme {
            Scheme::Pgp => {
                let own = self.own_pgp(&email.to_lowercase()).ok().flatten();
                match own {
                    Some(k) => openpgp::public_text(&k.to_public_key())
                        .ok()
                        .map(String::into_bytes),
                    None => self.known_for(scheme, email).map(|k| k.data.into_bytes()),
                }
            }
            Scheme::Smime => match self.own_smime(&email.to_lowercase()).ok().flatten() {
                Some(k) => k.certificate().ok(),
                None => self
                    .known_for(scheme, email)
                    .and_then(|k| BASE64_STANDARD.decode(k.data).ok()),
            },
        }
    }

    /// Applique la protection demandée. `only_me` : brouillon, chiffré pour nous seuls.
    pub(crate) fn secure(
        &self,
        account: &Account,
        d: &Draft,
        built: Built,
        only_me: bool,
    ) -> Result<Built> {
        let from = Self::sender(account, d).to_lowercase();
        let pgp_key = self.own_pgp(&from)?;
        let raw = match (&pgp_key, only_me) {
            // Offre notre clé : le correspondant pourra répondre en chiffrant.
            (Some(k), false) => match crypto::autocrypt_header(&from, &k.to_public_key()) {
                Some(mut head) => {
                    head.extend_from_slice(&built.raw);
                    head
                }
                None => built.raw,
            },
            _ => built.raw,
        };
        let plain = |raw| {
            Ok(Built {
                raw,
                envelope: built.envelope.clone(),
            })
        };
        // Un brouillon seulement signé n'a rien à cacher : signé à l'envoi.
        if d.protect == Protect::None || (only_me && d.protect == Protect::Sign) {
            return plain(raw);
        }
        let encrypt = d.protect == Protect::Encrypt;
        if encrypt && !only_me && !d.bcc.is_empty() {
            return Err(Error::invalid(
                "Un message chiffré trahirait ses copies cachées. Retirez-les, ou envoyez-leur un message à part.",
            ));
        }
        let to: Vec<String> = match (encrypt, only_me) {
            (true, false) => {
                d.to.iter()
                    .chain(&d.cc)
                    .map(|p| p.email.trim().to_string())
                    .collect()
            }
            _ => vec![],
        };
        let nonce = new_id()?;
        let smime_key = self.own_smime(&from)?;
        let find = |scheme| -> Option<Vec<Vec<u8>>> {
            to.iter().map(|e| self.recipient(scheme, e)).collect()
        };
        // Signature seule : S/MIME d'abord, lu par Outlook et Apple Mail sans rien installer.
        let order = if encrypt {
            [Scheme::Pgp, Scheme::Smime]
        } else {
            [Scheme::Smime, Scheme::Pgp]
        };
        for scheme in order {
            let Some(mut keys) = find(scheme) else {
                continue;
            };
            match (scheme, &pgp_key, &smime_key) {
                (Scheme::Pgp, Some(me), _) => {
                    // Pour nous aussi : sinon, illisible dans « Envoyés ».
                    let mut to: Vec<SignedPublicKey> = vec![me.to_public_key()];
                    for k in &keys {
                        to.push(openpgp::public(k)?);
                    }
                    return plain(crypto::protect(
                        &raw,
                        d.protect,
                        &Lock::Pgp { me, to },
                        &nonce,
                    )?);
                }
                (Scheme::Smime, _, Some(me)) => {
                    keys.push(me.certificate()?);
                    return plain(crypto::protect(
                        &raw,
                        d.protect,
                        &Lock::Smime { me, to: keys },
                        &nonce,
                    )?);
                }
                _ => {}
            }
        }
        if pgp_key.is_none() && smime_key.is_none() {
            return Err(Error::invalid(format!(
                "Aucune clé pour {from}. Créez-la dans Réglages, Chiffrement."
            )));
        }
        let missing = self.possible(&from, &to)?.missing.join(", ");
        Err(Error::invalid(format!(
            "Impossible de chiffrer : pas de clé pour {missing}."
        )))
    }
}
