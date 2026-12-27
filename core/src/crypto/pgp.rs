//! OpenPGP : clés, chiffrement et signatures (format PGP/MIME, RFC 3156).

use std::io::Read;

use pgp::{
    composed::{
        Deserializable, DetachedSignature, EncryptionCaps, KeyType, Message, MessageBuilder,
        SecretKeyParamsBuilder, SignedPublicKey, SignedSecretKey, SubkeyParamsBuilder, TheRing,
    },
    crypto::{ecc_curve::ECCCurve, hash::HashAlgorithm, sym::SymmetricKeyAlgorithm},
    packet::{Signature as Packet, SignatureType},
    types::{KeyDetails, Password, Timestamp, VerifyingKey},
};

use super::{KeyInfo, MAX_PLAIN, Verdict};
use crate::{Error, Result, model::Scheme};

fn bad(what: &str) -> impl Fn(pgp::errors::Error) -> Error {
    let what = what.to_string();
    move |_| Error::invalid(what.clone())
}

/// Nouvelle clé Curve25519, comprise par GnuPG et Thunderbird.
pub fn generate(name: &str, email: &str) -> Result<String> {
    let fail = || Error::invalid("La clé n'a pas pu être créée.");
    let name: String = name
        .chars()
        .filter(|c| !"<>".contains(*c) && !c.is_control())
        .collect();
    let id = format!("{} <{email}>", name.trim());
    let encrypt = SubkeyParamsBuilder::default()
        .key_type(KeyType::ECDH(ECCCurve::Curve25519Legacy))
        .can_sign(false)
        .can_encrypt(EncryptionCaps::All)
        .can_authenticate(false)
        .build()
        .map_err(|_| fail())?;
    let key = SecretKeyParamsBuilder::default()
        .key_type(KeyType::Ed25519Legacy)
        .can_certify(true)
        .can_sign(true)
        .can_encrypt(EncryptionCaps::None)
        .primary_user_id(id.trim().into())
        .subkeys(vec![encrypt])
        .build()
        .map_err(|_| fail())?
        .generate(&mut rand::rng())
        .map_err(|_| fail())?;
    armored(&key)
}

fn armored(key: &SignedSecretKey) -> Result<String> {
    key.to_armored_string(Default::default())
        .map_err(bad("Clé illisible."))
}

pub fn secret(text: &str) -> Result<SignedSecretKey> {
    SignedSecretKey::from_reader_single(text.as_bytes())
        .map(|(k, _)| k)
        .map_err(bad("Clé privée illisible."))
}

/// Lit une clé publique et vérifie que ses parties vont bien ensemble.
pub fn public(data: &[u8]) -> Result<SignedPublicKey> {
    let (key, _) =
        SignedPublicKey::from_reader_single(data).map_err(bad("Ce n'est pas une clé OpenPGP."))?;
    key.verify_bindings()
        .map_err(bad("Cette clé OpenPGP est endommagée ou falsifiée."))?;
    Ok(key)
}

/// Clé privée venue d'un autre logiciel. Son mot de passe est retiré : le coffre la protège.
pub fn import_secret(data: &[u8], password: &str) -> Result<String> {
    let (mut key, _) = SignedSecretKey::from_reader_single(data)
        .map_err(bad("Ce fichier ne contient pas de clé privée OpenPGP."))?;
    key.verify_bindings()
        .map_err(bad("Cette clé OpenPGP est endommagée ou falsifiée."))?;
    let wrong = || Error::invalid("Mot de passe de la clé incorrect.");
    let password = Password::from(password);
    if key.primary_key.secret_params().is_encrypted() {
        key.primary_key
            .remove_password(&password)
            .map_err(|_| wrong())?;
    }
    for k in &mut key.secret_subkeys {
        if k.key.secret_params().is_encrypted() {
            k.key.remove_password(&password).map_err(|_| wrong())?;
        }
    }
    armored(&key)
}

/// Copie de sauvegarde, protégée par un mot de passe.
pub fn export_secret(text: &str, password: &str) -> Result<String> {
    let mut key = secret(text)?;
    let password = Password::from(password);
    let mut rng = rand::rng();
    let fail = bad("La clé n'a pas pu être protégée.");
    key.primary_key
        .set_password(&mut rng, &password)
        .map_err(&fail)?;
    for k in &mut key.secret_subkeys {
        k.key.set_password(&mut rng, &password).map_err(&fail)?;
    }
    armored(&key)
}

pub fn public_text(key: &SignedPublicKey) -> Result<String> {
    key.to_armored_string(Default::default())
        .map_err(bad("Clé illisible."))
}

pub fn public_bytes(key: &SignedPublicKey) -> Result<Vec<u8>> {
    use pgp::ser::Serialize;
    key.to_bytes().map_err(bad("Clé illisible."))
}

/// Date de fin portée par la signature la plus récente, s'il y en a une.
fn expiry<'a>(created: Timestamp, sigs: impl Iterator<Item = &'a Packet>) -> Option<i64> {
    let last = sigs.max_by_key(|s| s.created().map_or(0, Timestamp::as_secs))?;
    let life = last.key_expiration_time()?.as_secs().filter(|s| *s > 0)?;
    Some(i64::from(created.as_secs()) + i64::from(life))
}

fn primary_sigs(key: &SignedPublicKey) -> impl Iterator<Item = &Packet> {
    let users = key.details.users.iter().flat_map(|u| &u.signatures);
    key.details.direct_signatures.iter().chain(users)
}

fn revoked(key: &SignedPublicKey) -> bool {
    !key.details.revocation_signatures.is_empty()
}

pub fn info(key: &SignedPublicKey) -> KeyInfo {
    let mut emails = vec![];
    let mut name = String::new();
    for u in &key.details.users {
        // Une identité révoquée ne représente plus personne.
        if u.signatures
            .iter()
            .any(|s| s.typ() == Some(SignatureType::CertRevocation))
        {
            continue;
        }
        let id = String::from_utf8_lossy(u.id.id()).into_owned();
        let (n, e) = match id.rsplit_once('<') {
            Some((n, e)) => (
                n.trim().to_string(),
                e.trim_end_matches('>').trim().to_lowercase(),
            ),
            None => (String::new(), id.trim().to_lowercase()),
        };
        if name.is_empty() {
            name = n;
        }
        if e.contains('@') && !emails.contains(&e) {
            emails.push(e);
        }
    }
    KeyInfo {
        scheme: Scheme::Pgp,
        emails,
        fingerprint: key.fingerprint().to_string().to_uppercase(),
        issuer: name,
        expires: expiry(key.primary_key.created_at(), primary_sigs(key)),
        revoked: revoked(key),
        can_encrypt: encryption_key(key).is_some(),
    }
}

enum Target<'a> {
    Primary(&'a SignedPublicKey),
    Sub(&'a pgp::composed::SignedPublicSubKey),
}

/// Partie de la clé qui sert à chiffrer aujourd'hui : ni révoquée, ni expirée.
fn encryption_key(key: &SignedPublicKey) -> Option<Target<'_>> {
    let now = crate::later::now();
    let alive = |e: Option<i64>| e.is_none_or(|e| e > now);
    if revoked(key) || !alive(expiry(key.primary_key.created_at(), primary_sigs(key))) {
        return None;
    }
    let sub = key
        .public_subkeys
        .iter()
        .filter(|s| {
            let binding = || {
                s.signatures
                    .iter()
                    .filter(|x| x.typ() == Some(SignatureType::SubkeyBinding))
            };
            s.key.algorithm().can_encrypt()
                && !s
                    .signatures
                    .iter()
                    .any(|x| x.typ() == Some(SignatureType::SubkeyRevocation))
                && binding()
                    .any(|x| x.key_flags().encrypt_comms() || x.key_flags().encrypt_storage())
                && alive(expiry(s.key.created_at(), binding()))
        })
        .max_by_key(|s| s.key.created_at().as_secs());
    if let Some(s) = sub {
        return Some(Target::Sub(s));
    }
    let direct = key.primary_key.algorithm().can_encrypt()
        && primary_sigs(key)
            .any(|x| x.key_flags().encrypt_comms() || x.key_flags().encrypt_storage());
    direct.then_some(Target::Primary(key))
}

/// Sous-clé prévue pour signer ; à défaut, la clé principale signe.
fn signing_subkey(key: &SignedSecretKey) -> Option<&pgp::composed::SignedSecretSubKey> {
    key.secret_subkeys.iter().find(|s| {
        s.signatures
            .iter()
            .any(|x| x.typ() == Some(SignatureType::SubkeyBinding) && x.key_flags().sign())
            && !s
                .signatures
                .iter()
                .any(|x| x.typ() == Some(SignatureType::SubkeyRevocation))
    })
}

/// Signe puis chiffre. Le résultat est un bloc « BEGIN PGP MESSAGE ».
pub fn encrypt(plain: &[u8], to: &[SignedPublicKey], from: &SignedSecretKey) -> Result<String> {
    let fail = bad("Le chiffrement OpenPGP a échoué.");
    let mut rng = rand::rng();
    let mut b = MessageBuilder::from_bytes("", plain.to_vec())
        .seipd_v1(&mut rng, SymmetricKeyAlgorithm::AES256);
    for key in to {
        let missing = || {
            Error::invalid(
                "La clé OpenPGP d'un destinataire a expiré ou ne permet pas de chiffrer.",
            )
        };
        match encryption_key(key).ok_or_else(missing)? {
            Target::Primary(k) => b.encrypt_to_key(&mut rng, &k.primary_key).map_err(&fail)?,
            Target::Sub(s) => b.encrypt_to_key(&mut rng, &s.key).map_err(&fail)?,
        };
    }
    match signing_subkey(from) {
        Some(k) => b.sign(&k.key, Password::empty(), HashAlgorithm::Sha256),
        None => b.sign(&from.primary_key, Password::empty(), HashAlgorithm::Sha256),
    };
    b.to_armored_string(&mut rng, Default::default())
        .map_err(&fail)
}

pub fn sign(data: &[u8], from: &SignedSecretKey) -> Result<String> {
    let fail = bad("La signature OpenPGP a échoué.");
    let (rng, none, hash) = (&mut rand::rng(), Password::empty(), HashAlgorithm::Sha256);
    let mut out = match signing_subkey(from) {
        Some(k) => DetachedSignature::sign_binary_data(rng, &k.key, &none, hash, data),
        None => DetachedSignature::sign_binary_data(rng, &from.primary_key, &none, hash, data),
    }
    .and_then(|s| s.to_armored_string(Default::default()))
    .map_err(&fail)?;
    if !out.ends_with('\n') {
        out.push('\n');
    }
    Ok(out)
}

/// Partie d'une clé publique capable de signer.
#[derive(Clone, Copy)]
enum Part<'a> {
    Primary(&'a pgp::packet::PublicKey),
    Sub(&'a pgp::packet::PublicSubkey),
}

impl<'a> Part<'a> {
    fn key(self) -> &'a dyn VerifyingKey {
        match self {
            Self::Primary(k) => k,
            Self::Sub(k) => k,
        }
    }
}

fn verifiers(key: &SignedPublicKey) -> Vec<Part<'_>> {
    let mut out = vec![Part::Primary(&key.primary_key)];
    for s in &key.public_subkeys {
        let signs = s
            .signatures
            .iter()
            .any(|x| x.typ() == Some(SignatureType::SubkeyBinding) && x.key_flags().sign());
        let dead = s
            .signatures
            .iter()
            .any(|x| x.typ() == Some(SignatureType::SubkeyRevocation));
        if signs && !dead {
            out.push(Part::Sub(&s.key));
        }
    }
    out
}

/// Vrai si la signature se réclame de l'une des parties de cette clé.
fn claims(sig: &Packet, key: &SignedPublicKey) -> bool {
    verifiers(key).iter().any(|k| {
        let k = k.key();
        sig.issuer_key_id().contains(&&k.legacy_key_id())
            || sig.issuer_fingerprint().contains(&&k.fingerprint())
    })
}

fn judge(sig: &Packet, keys: &[SignedPublicKey], check: impl Fn(Part<'_>) -> bool) -> Verdict {
    let mut claimed = false;
    for key in keys.iter().filter(|k| claims(sig, k)) {
        if verifiers(key).into_iter().any(&check) {
            let info = info(key);
            let at = sig.created().map_or(0, |t| i64::from(t.as_secs()));
            // Une clé expirée depuis reste valable pour ce qu'elle a signé avant.
            return if info.revoked || info.expires.is_some_and(|e| e < at) {
                Verdict::Expired(info)
            } else {
                Verdict::Good(info)
            };
        }
        // Deux clés peuvent partager un identifiant court : on les essaie toutes.
        claimed = true;
    }
    if claimed {
        Verdict::Bad
    } else {
        Verdict::NoKey
    }
}

/// Vérifie une signature détachée.
pub fn verify(data: &[u8], sig: &[u8], keys: &[SignedPublicKey]) -> Verdict {
    let Ok((sig, _)) = DetachedSignature::from_reader_single(sig) else {
        return Verdict::Bad;
    };
    judge(&sig.signature, keys, |k| {
        match k {
            Part::Primary(k) => sig.signature.verify(k, data),
            Part::Sub(k) => sig.signature.verify(k, data),
        }
        .is_ok()
    })
}

/// Déchiffre, et vérifie la signature éventuelle qui accompagne le texte.
pub fn decrypt(
    data: &[u8],
    mine: &[SignedSecretKey],
    keys: &[SignedPublicKey],
) -> Result<(Vec<u8>, Option<Verdict>)> {
    let broken = || Error::invalid("Ce message chiffré est endommagé.");
    let message = match Message::from_reader(std::io::Cursor::new(data.to_vec())) {
        Ok((m, _)) => m,
        Err(_) => return Err(broken()),
    };
    let empty = Password::empty();
    let ring = TheRing {
        secret_keys: mine.iter().collect(),
        key_passwords: vec![&empty],
        ..TheRing::default()
    };
    if !message.is_encrypted() {
        return Err(broken());
    }
    let (mut message, _) = message
        .decrypt_the_ring(ring, true)
        .map_err(|_| Error::invalid("Aucune de vos clés n'ouvre ce message."))?;
    // Un message compressé peut contenir un message signé, lui-même compressé : profondeur bornée.
    for _ in 0..3 {
        if !message.is_compressed() {
            break;
        }
        message = message.decompress().map_err(|_| broken())?;
    }
    let mut plain = vec![];
    // La lecture jusqu'au bout contrôle aussi l'intégrité ; sans elle, rien n'est montré.
    (&mut message)
        .take(MAX_PLAIN as u64 + 1)
        .read_to_end(&mut plain)
        .map_err(|_| broken())?;
    if plain.len() > MAX_PLAIN {
        return Err(Error::invalid("Ce message chiffré est trop volumineux."));
    }
    let verdict = match &message {
        Message::Signed { reader, .. } => {
            let mut best = Verdict::NoKey;
            for i in 0..reader.num_signatures().unwrap_or(0) {
                let Ok(Some(sig)) = reader.signature(i) else {
                    continue;
                };
                best = judge(sig, keys, |k| {
                    message.verify_nested_explicit(i, k.key()).is_ok()
                });
                if matches!(best, Verdict::Good(_)) {
                    break;
                }
            }
            Some(best)
        }
        _ => None,
    };
    Ok((plain, verdict))
}
