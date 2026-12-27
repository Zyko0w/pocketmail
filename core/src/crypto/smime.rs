//! S/MIME : certificats X.509 et messages CMS (RFC 8551).
//!
//! Le certificat voyage avec la signature. On vérifie la signature, les dates et l'adresse ; en
//! revanche l'autorité émettrice n'est pas contrôlée. La confiance repose donc, comme pour
//! OpenPGP, sur la première rencontre : tout changement de certificat est signalé.

use aes::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
use base64::{Engine, prelude::BASE64_STANDARD};
use cms::{
    cert::{CertificateChoices, IssuerAndSerialNumber},
    content_info::{CmsVersion, ContentInfo},
    enveloped_data::{
        EncryptedContentInfo, EnvelopedData, KeyTransRecipientInfo, RecipientIdentifier,
        RecipientInfo, RecipientInfos,
    },
    signed_data::{
        CertificateSet, EncapsulatedContentInfo, SignedData, SignerIdentifier, SignerInfo,
        SignerInfos,
    },
};
use p256::ecdsa::signature::hazmat::PrehashVerifier;
use rsa::{
    Oaep, Pkcs1v15Encrypt, Pkcs1v15Sign, PrivateKey, Pss, PublicKey, pkcs8::DecodePrivateKey,
    traits::PublicKeyParts,
};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use x509_cert::{
    Certificate,
    attr::Attribute,
    der::{
        Any, Decode, Encode, Tag, Tagged,
        asn1::{ObjectIdentifier, OctetString, SetOfVec, UtcTime},
    },
    ext::pkix::{KeyUsage, SubjectAltName, SubjectKeyIdentifier, name::GeneralName},
    spki::{AlgorithmIdentifierOwned, DecodePublicKey},
};
use zeroize::Zeroizing;

use super::{KeyInfo, Verdict, ber};
use crate::{Error, Result, model::Scheme};

const fn oid(s: &str) -> ObjectIdentifier {
    ObjectIdentifier::new_unwrap(s)
}
const DATA: ObjectIdentifier = oid("1.2.840.113549.1.7.1");
const SIGNED: ObjectIdentifier = oid("1.2.840.113549.1.7.2");
const ENVELOPED: ObjectIdentifier = oid("1.2.840.113549.1.7.3");
const RSA: ObjectIdentifier = oid("1.2.840.113549.1.1.1");
const RSA_OAEP: ObjectIdentifier = oid("1.2.840.113549.1.1.7");
const RSA_PSS: ObjectIdentifier = oid("1.2.840.113549.1.1.10");
const SHA256: ObjectIdentifier = oid("2.16.840.1.101.3.4.2.1");
const SHA384: ObjectIdentifier = oid("2.16.840.1.101.3.4.2.2");
const SHA512: ObjectIdentifier = oid("2.16.840.1.101.3.4.2.3");
const AES128: ObjectIdentifier = oid("2.16.840.1.101.3.4.1.2");
const AES192: ObjectIdentifier = oid("2.16.840.1.101.3.4.1.22");
const AES256: ObjectIdentifier = oid("2.16.840.1.101.3.4.1.42");
const DES3: ObjectIdentifier = oid("1.2.840.113549.3.7");
const CONTENT_TYPE: ObjectIdentifier = oid("1.2.840.113549.1.9.3");
const MESSAGE_DIGEST: ObjectIdentifier = oid("1.2.840.113549.1.9.4");
const SIGNING_TIME: ObjectIdentifier = oid("1.2.840.113549.1.9.5");
const EMAIL: ObjectIdentifier = oid("1.2.840.113549.1.9.1");
const COMMON_NAME: ObjectIdentifier = oid("2.5.4.3");
const P256: ObjectIdentifier = oid("1.2.840.10045.3.1.7");
const P384: ObjectIdentifier = oid("1.3.132.0.34");

/// Certificat et clé privée de l'utilisateur, tels que rangés dans le coffre.
#[derive(Serialize, Deserialize)]
pub struct Identity {
    /// PKCS#8, en base64.
    key: String,
    /// Le certificat de l'utilisateur d'abord, puis la chaîne ; DER en base64.
    certs: Vec<String>,
}

impl Drop for Identity {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.key.zeroize();
    }
}

fn der_err<E>(_: E) -> Error {
    Error::invalid("Données S/MIME illisibles.")
}

pub fn certificate(der: &[u8]) -> Result<Certificate> {
    Certificate::from_der(der).map_err(|_| Error::invalid("Certificat illisible."))
}

/// Certificat au format DER ou PEM.
pub fn read_certificate(data: &[u8]) -> Result<Vec<u8>> {
    let text = String::from_utf8_lossy(data);
    let der = match text.split_once("-----BEGIN CERTIFICATE-----") {
        Some((_, rest)) => {
            let body: String = rest
                .split("-----END")
                .next()
                .unwrap_or_default()
                .split_whitespace()
                .collect();
            BASE64_STANDARD.decode(body).map_err(der_err)?
        }
        None => data.to_vec(),
    };
    certificate(&der)?;
    Ok(der)
}

fn emails(c: &Certificate) -> Vec<String> {
    let tbs = c.tbs_certificate();
    let mut out: Vec<String> = vec![];
    if let Ok(Some((_, san))) = tbs.get_extension::<SubjectAltName>() {
        for n in san.0 {
            if let GeneralName::Rfc822Name(e) = n {
                out.push(e.as_str().to_lowercase());
            }
        }
    }
    // Anciens certificats : l'adresse est dans le nom du titulaire.
    if out.is_empty() {
        out.extend(attribute(tbs.subject(), EMAIL).map(|e| e.to_lowercase()));
    }
    out
}

fn attribute(name: &x509_cert::name::Name, wanted: ObjectIdentifier) -> Option<String> {
    name.iter()
        .find(|a| a.oid == wanted)
        .map(|a| String::from_utf8_lossy(a.value.value()).into_owned())
}

pub fn info(der: &[u8]) -> Result<KeyInfo> {
    let c = certificate(der)?;
    let tbs = c.tbs_certificate();
    let validity = tbs.validity();
    let usage = tbs
        .get_extension::<KeyUsage>()
        .ok()
        .flatten()
        .map(|(_, u)| u);
    let secs = |t: &x509_cert::time::Time| {
        i64::try_from(t.to_unix_duration().as_secs()).unwrap_or(i64::MAX)
    };
    let now = crate::later::now();
    let issuer = tbs.issuer();
    Ok(KeyInfo {
        scheme: Scheme::Smime,
        emails: emails(&c),
        fingerprint: sha2::Sha256::digest(der)
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect(),
        issuer: attribute(issuer, COMMON_NAME).unwrap_or_else(|| issuer.to_string()),
        expires: Some(secs(&validity.not_after)),
        revoked: false,
        can_encrypt: rsa_key(&c).is_ok()
            && usage.is_none_or(|u| u.key_encipherment())
            && secs(&validity.not_before) <= now + 3600
            && secs(&validity.not_after) > now,
    })
}

fn rsa_key(c: &Certificate) -> Result<PublicKey> {
    let spki = c
        .tbs_certificate()
        .subject_public_key_info()
        .to_der()
        .map_err(der_err)?;
    PublicKey::from_public_key_der(&spki)
        .map_err(|_| Error::invalid("Ce certificat n'utilise pas RSA."))
}

impl Identity {
    /// Fichier `.p12` ou `.pfx` remis par l'autorité de certification.
    pub fn import(data: &[u8], password: &str) -> Result<Self> {
        let store = p12_keystore::KeyStore::from_pkcs12(
            data,
            password,
            p12_keystore::Pkcs12ImportPolicy::Relaxed,
        )
        .map_err(|_| Error::invalid("Mot de passe incorrect, ou fichier .p12 illisible."))?;
        let (_, chain) = store
            .private_key_chain()
            .ok_or_else(|| Error::invalid("Ce fichier ne contient pas de clé privée."))?;
        let key = PrivateKey::from_pkcs8_der(chain.key().as_der())
            .map_err(|_| Error::invalid("Seuls les certificats RSA sont pris en charge."))?;
        // L'ordre de la chaîne n'est pas garanti : le bon certificat est celui de cette clé.
        let public = key.to_public_key();
        let mut certs: Vec<Vec<u8>> = chain.certs().iter().map(|c| c.as_der().to_vec()).collect();
        let own = certs
            .iter()
            .position(|c| {
                certificate(c)
                    .and_then(|c| rsa_key(&c))
                    .is_ok_and(|k| k == public)
            })
            .ok_or_else(|| Error::invalid("Le certificat ne correspond pas à la clé privée."))?;
        certs.swap(0, own);
        certs.truncate(4);
        Ok(Self {
            key: BASE64_STANDARD.encode(chain.key().as_der()),
            certs: certs.iter().map(|c| BASE64_STANDARD.encode(c)).collect(),
        })
    }

    pub fn certificate(&self) -> Result<Vec<u8>> {
        let first = self.certs.first().ok_or_else(|| der_err(()))?;
        BASE64_STANDARD.decode(first).map_err(der_err)
    }

    fn private(&self) -> Result<PrivateKey> {
        let der = Zeroizing::new(BASE64_STANDARD.decode(&self.key).map_err(der_err)?);
        PrivateKey::from_pkcs8_der(&der).map_err(der_err)
    }
}

fn algorithm(oid: ObjectIdentifier, null: bool) -> AlgorithmIdentifierOwned {
    AlgorithmIdentifierOwned {
        oid,
        parameters: null.then(Any::null),
    }
}

fn wrap<T: Encode>(kind: ObjectIdentifier, v: &T) -> Result<Vec<u8>> {
    let content = Any::from_der(&v.to_der().map_err(der_err)?).map_err(der_err)?;
    ContentInfo {
        content_type: kind,
        content,
    }
    .to_der()
    .map_err(der_err)
}

fn one(oid: ObjectIdentifier, v: &impl Encode) -> Result<Attribute> {
    let any = Any::from_der(&v.to_der().map_err(der_err)?).map_err(der_err)?;
    Ok(Attribute {
        oid,
        values: SetOfVec::try_from(vec![any]).map_err(der_err)?,
    })
}

/// Signature détachée (`smime.p7s`).
pub fn sign(data: &[u8], id: &Identity) -> Result<Vec<u8>> {
    let own = certificate(&id.certificate()?)?;
    let digest = OctetString::new(sha2::Sha256::digest(data).to_vec()).map_err(der_err)?;
    let now = std::time::SystemTime::now();
    let time = UtcTime::from_system_time(now).map_err(der_err)?;
    let attrs = SetOfVec::try_from(vec![
        one(CONTENT_TYPE, &DATA)?,
        one(SIGNING_TIME, &time)?,
        one(MESSAGE_DIGEST, &digest)?,
    ])
    .map_err(der_err)?;
    let hash = sha2::Sha256::digest(attrs.to_der().map_err(der_err)?);
    let signature = id
        .private()?
        .sign_with_rng(&mut rand::rng(), Pkcs1v15Sign::new::<sha2::Sha256>(), &hash)
        .map_err(|_| Error::invalid("La signature S/MIME a échoué."))?;
    let tbs = own.tbs_certificate();
    let info = SignerInfo {
        version: CmsVersion::V1,
        sid: SignerIdentifier::IssuerAndSerialNumber(IssuerAndSerialNumber {
            issuer: tbs.issuer().clone(),
            serial_number: tbs.serial_number().clone(),
        }),
        digest_alg: algorithm(SHA256, false),
        signed_attrs: Some(attrs),
        signature_algorithm: algorithm(RSA, true),
        signature: OctetString::new(signature).map_err(der_err)?,
        unsigned_attrs: None,
    };
    let mut certs = SetOfVec::new();
    for c in &id.certs {
        let c = certificate(&BASE64_STANDARD.decode(c).map_err(der_err)?)?;
        certs
            .insert(CertificateChoices::Certificate(c))
            .map_err(der_err)?;
    }
    wrap(
        SIGNED,
        &SignedData {
            version: CmsVersion::V1,
            digest_algorithms: SetOfVec::try_from(vec![algorithm(SHA256, false)])
                .map_err(der_err)?,
            encap_content_info: EncapsulatedContentInfo {
                econtent_type: DATA,
                econtent: None,
            },
            certificates: Some(CertificateSet(certs)),
            crls: None,
            signer_infos: SignerInfos(SetOfVec::try_from(vec![info]).map_err(der_err)?),
        },
    )
}

/// Chiffre pour tous ces certificats (`smime.p7m`).
pub fn encrypt(plain: &[u8], to: &[Vec<u8>]) -> Result<Vec<u8>> {
    let fail = || Error::invalid("Le chiffrement S/MIME a échoué.");
    let (mut key, mut iv) = (Zeroizing::new([0u8; 32]), [0u8; 16]);
    getrandom::fill(key.as_mut()).map_err(|_| fail())?;
    getrandom::fill(&mut iv).map_err(|_| fail())?;
    let sealed = cbc::Encryptor::<aes::Aes256>::new_from_slices(key.as_ref(), &iv)
        .map_err(|_| fail())?
        .encrypt_padded_vec::<Pkcs7>(plain);
    let mut infos = vec![];
    for der in to {
        if !info(der)?.can_encrypt {
            return Err(Error::invalid(
                "Le certificat d'un destinataire a expiré ou ne permet pas de chiffrer.",
            ));
        }
        let c = certificate(der)?;
        let wrapped = rsa_key(&c)?
            .encrypt(&mut rand::rng(), Pkcs1v15Encrypt, key.as_ref())
            .map_err(|_| fail())?;
        let tbs = c.tbs_certificate();
        infos.push(RecipientInfo::Ktri(KeyTransRecipientInfo {
            version: CmsVersion::V0,
            rid: RecipientIdentifier::IssuerAndSerialNumber(IssuerAndSerialNumber {
                issuer: tbs.issuer().clone(),
                serial_number: tbs.serial_number().clone(),
            }),
            key_enc_alg: algorithm(RSA, true),
            enc_key: OctetString::new(wrapped).map_err(der_err)?,
        }));
    }
    let mut set = SetOfVec::new();
    for i in infos {
        // Deux adresses peuvent partager un certificat.
        let _ = set.insert(i);
    }
    let iv = OctetString::new(iv.to_vec()).map_err(der_err)?;
    wrap(
        ENVELOPED,
        &EnvelopedData {
            version: CmsVersion::V0,
            originator_info: None,
            recip_infos: RecipientInfos(set),
            encrypted_content: EncryptedContentInfo {
                content_type: DATA,
                content_enc_alg: AlgorithmIdentifierOwned {
                    oid: AES256,
                    parameters: Some(
                        Any::from_der(&iv.to_der().map_err(der_err)?).map_err(der_err)?,
                    ),
                },
                encrypted_content: Some(OctetString::new(sealed).map_err(der_err)?),
            },
            unprotected_attrs: None,
        },
    )
}

fn open(der: &[u8], kind: ObjectIdentifier) -> Result<Vec<u8>> {
    let c = ContentInfo::from_der(&ber::to_der(der, kind == ENVELOPED).ok_or_else(|| der_err(()))?)
        .map_err(der_err)?;
    if c.content_type != kind {
        return Err(der_err(()));
    }
    c.content.to_der().map_err(der_err)
}

/// `true` si ce contenu CMS est signé et non chiffré (les deux portent le même type MIME).
pub fn is_signed(der: &[u8]) -> bool {
    open(der, SIGNED).is_ok()
}

fn same_id(rid: &RecipientIdentifier, c: &Certificate) -> bool {
    let tbs = c.tbs_certificate();
    match rid {
        RecipientIdentifier::IssuerAndSerialNumber(i) => {
            i.serial_number == *tbs.serial_number() && i.issuer == *tbs.issuer()
        }
        RecipientIdentifier::SubjectKeyIdentifier(k) => key_id(c).is_some_and(|x| x.0 == k.0),
    }
}

fn key_id(c: &Certificate) -> Option<SubjectKeyIdentifier> {
    c.tbs_certificate()
        .get_extension::<SubjectKeyIdentifier>()
        .ok()
        .flatten()
        .map(|(_, k)| k)
}

pub fn decrypt(der: &[u8], mine: &[Identity]) -> Result<Vec<u8>> {
    // Même message pour toute panne de déchiffrement : ne rien apprendre à un attaquant.
    let broken = || Error::invalid("Ce message chiffré est endommagé.");
    let e = EnvelopedData::from_der(&open(der, ENVELOPED)?).map_err(der_err)?;
    let mut found = None;
    for id in mine {
        let c = certificate(&id.certificate()?)?;
        for r in e.recip_infos.0.iter() {
            if let RecipientInfo::Ktri(k) = r
                && same_id(&k.rid, &c)
            {
                found = Some((k, id));
            }
        }
    }
    let (k, id) =
        found.ok_or_else(|| Error::invalid("Aucun de vos certificats n'ouvre ce message."))?;
    let private = id.private()?;
    let data = k.enc_key.as_bytes();
    let rng = &mut rand::rng();
    let key = Zeroizing::new(match k.key_enc_alg.oid {
        RSA => private
            .decrypt_blinded(rng, Pkcs1v15Encrypt, data)
            .map_err(|_| broken())?,
        // L'empreinte utilisée n'est pas toujours annoncée clairement : les deux usuelles.
        RSA_OAEP => private
            .decrypt_blinded(rng, Oaep::<sha2::Sha256>::new(), data)
            .or_else(|_| private.decrypt_blinded(&mut rand::rng(), Oaep::<sha1::Sha1>::new(), data))
            .map_err(|_| broken())?,
        _ => return Err(Error::invalid("Chiffrement S/MIME non pris en charge.")),
    });
    let c = &e.encrypted_content;
    let iv = c
        .content_enc_alg
        .parameters
        .as_ref()
        .map(|p| p.value().to_vec())
        .unwrap_or_default();
    let body = c.encrypted_content.as_ref().ok_or_else(broken)?.as_bytes();
    macro_rules! open {
        ($cipher:ty) => {
            cbc::Decryptor::<$cipher>::new_from_slices(&key, &iv)
                .map_err(|_| broken())?
                .decrypt_padded_vec::<Pkcs7>(body)
                .map_err(|_| broken())
        };
    }
    match c.content_enc_alg.oid {
        AES128 => open!(aes::Aes128),
        AES192 => open!(aes::Aes192),
        AES256 => open!(aes::Aes256),
        DES3 => open!(des::TdesEde3),
        _ => Err(Error::invalid("Chiffrement S/MIME non pris en charge.")),
    }
}

fn hash(alg: ObjectIdentifier, data: &[u8]) -> Option<Vec<u8>> {
    Some(match alg {
        SHA256 => sha2::Sha256::digest(data).to_vec(),
        SHA384 => sha2::Sha384::digest(data).to_vec(),
        SHA512 => sha2::Sha512::digest(data).to_vec(),
        // SHA-1 et MD5 se falsifient : une telle signature ne prouve plus rien.
        _ => return None,
    })
}

fn check(
    c: &Certificate,
    sig_alg: ObjectIdentifier,
    digest_alg: ObjectIdentifier,
    digest: &[u8],
    sig: &[u8],
) -> bool {
    let spki = c.tbs_certificate().subject_public_key_info();
    if spki.algorithm.oid == RSA {
        let Ok(key) = rsa_key(c) else { return false };
        // Une clé trop courte se casse.
        if key.size() < 256 {
            return false;
        }
        if sig_alg == RSA_PSS {
            // La longueur du sel varie selon les logiciels ; elle n'a pas d'effet sur la sûreté.
            let most = key.size().saturating_sub(digest.len() + 2);
            return [digest.len(), most, 20]
                .into_iter()
                .any(|salt| match digest_alg {
                    SHA256 => key
                        .verify(Pss::<sha2::Sha256>::new_with_salt(salt), digest, sig)
                        .is_ok(),
                    SHA384 => key
                        .verify(Pss::<sha2::Sha384>::new_with_salt(salt), digest, sig)
                        .is_ok(),
                    SHA512 => key
                        .verify(Pss::<sha2::Sha512>::new_with_salt(salt), digest, sig)
                        .is_ok(),
                    _ => false,
                });
        }
        return match digest_alg {
            SHA256 => key.verify(Pkcs1v15Sign::new::<sha2::Sha256>(), digest, sig),
            SHA384 => key.verify(Pkcs1v15Sign::new::<sha2::Sha384>(), digest, sig),
            SHA512 => key.verify(Pkcs1v15Sign::new::<sha2::Sha512>(), digest, sig),
            _ => return false,
        }
        .is_ok();
    }
    let curve = spki
        .algorithm
        .parameters
        .as_ref()
        .and_then(|p| p.decode_as::<ObjectIdentifier>().ok());
    let point = spki.subject_public_key.raw_bytes();
    match curve {
        Some(P256) => p256::ecdsa::VerifyingKey::from_sec1_bytes(point).is_ok_and(|k| {
            p256::ecdsa::Signature::from_der(sig)
                .is_ok_and(|s| k.verify_prehash(digest, &s).is_ok())
        }),
        Some(P384) => p384::ecdsa::VerifyingKey::from_sec1_bytes(point).is_ok_and(|k| {
            p384::ecdsa::Signature::from_der(sig)
                .is_ok_and(|s| k.verify_prehash(digest, &s).is_ok())
        }),
        _ => false,
    }
}

/// Vérifie une signature. `data` : le texte signé s'il voyage à part. Renvoie le verdict, le
/// certificat du signataire et le texte contenu dans la signature, s'il y est.
pub fn verify(der: &[u8], data: Option<&[u8]>) -> Result<(Verdict, Option<Vec<u8>>, Vec<u8>)> {
    let s = SignedData::from_der(&open(der, SIGNED)?).map_err(der_err)?;
    let inner = match &s.encap_content_info.econtent {
        Some(a) if a.tag() == Tag::OctetString => a.value().to_vec(),
        _ => vec![],
    };
    let content = data.unwrap_or(&inner);
    let certs: Vec<Certificate> = s
        .certificates
        .iter()
        .flat_map(|c| c.0.iter())
        .filter_map(|c| match c {
            CertificateChoices::Certificate(c) => Some(c.clone()),
            CertificateChoices::Other(_) => None,
        })
        .collect();
    let mut verdict = Verdict::NoKey;
    let mut cert = None;
    for i in s.signer_infos.0.iter() {
        let found = certs.iter().find(|c| match &i.sid {
            SignerIdentifier::IssuerAndSerialNumber(x) => {
                x.serial_number == *c.tbs_certificate().serial_number()
                    && x.issuer == *c.tbs_certificate().issuer()
            }
            SignerIdentifier::SubjectKeyIdentifier(k) => key_id(c).is_some_and(|x| x.0 == k.0),
        });
        let Some(c) = found else { continue };
        verdict = Verdict::Bad;
        let alg = i.digest_alg.oid;
        let Some(sum) = hash(alg, content) else {
            continue;
        };
        let digest = match &i.signed_attrs {
            None => sum,
            Some(attrs) => {
                let get = |o| {
                    attrs
                        .iter()
                        .find(|a| a.oid == o)
                        .filter(|a| a.values.len() == 1)
                        .and_then(|a| a.values.get(0))
                };
                let same = get(MESSAGE_DIGEST).is_some_and(|v| v.value() == sum.as_slice())
                    && get(CONTENT_TYPE).and_then(|v| v.decode_as::<ObjectIdentifier>().ok())
                        == Some(s.encap_content_info.econtent_type);
                let Some(d) = attrs
                    .to_der()
                    .ok()
                    .and_then(|a| hash(alg, &a))
                    .filter(|_| same)
                else {
                    continue;
                };
                d
            }
        };
        if check(
            c,
            i.signature_algorithm.oid,
            alg,
            &digest,
            i.signature.as_bytes(),
        ) {
            let raw = c.to_der().map_err(der_err)?;
            let k = info(&raw)?;
            let at = crate::later::now();
            verdict = if k.expires.is_some_and(|e| e < at) {
                Verdict::Expired(k)
            } else {
                Verdict::Good(k)
            };
            cert = Some(raw);
            break;
        }
    }
    Ok((verdict, cert, inner))
}
