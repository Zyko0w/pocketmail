//! S/MIME : certificats X.509 et messages CMS (RFC 8551).
//!
//! Le certificat voyage avec la signature. On vérifie ici la signature, les dates, l'usage prévu
//! et l'adresse ; l'autorité émettrice est contrôlée par [`super::issuers`]. Comme pour OpenPGP,
//! tout changement de certificat est signalé.

use aes::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use base64::{Engine, prelude::BASE64_STANDARD};
use cms::{
    authenveloped_data::AuthEnvelopedData,
    cert::{CertificateChoices, IssuerAndSerialNumber},
    content_info::{CmsVersion, ContentInfo},
    enveloped_data::{
        EncryptedContentInfo, EnvelopedData, KeyAgreeRecipientIdentifier, KeyAgreeRecipientInfo,
        KeyTransRecipientInfo, OriginatorIdentifierOrKey, OriginatorPublicKey,
        RecipientEncryptedKey, RecipientIdentifier, RecipientInfo, RecipientInfos,
    },
    signed_data::{
        CertificateSet, EncapsulatedContentInfo, SignedData, SignerIdentifier, SignerInfo,
        SignerInfos,
    },
};
use p256::{
    ecdsa::signature::hazmat::{PrehashSigner, PrehashVerifier},
    elliptic_curve::{Generate, sec1::ToSec1Point},
};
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
        Any, Decode, Encode, Sequence, Tag, Tagged,
        asn1::{BitString, ObjectIdentifier, OctetString, SetOfVec, UtcTime},
    },
    ext::pkix::{
        ExtendedKeyUsage, KeyUsage, SubjectAltName, SubjectKeyIdentifier, name::GeneralName,
    },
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
const AUTH_ENVELOPED: ObjectIdentifier = oid("1.2.840.113549.1.9.16.1.23");
const RSA: ObjectIdentifier = oid("1.2.840.113549.1.1.1");
const RSA_OAEP: ObjectIdentifier = oid("1.2.840.113549.1.1.7");
const RSA_PSS: ObjectIdentifier = oid("1.2.840.113549.1.1.10");
const SHA256: ObjectIdentifier = oid("2.16.840.1.101.3.4.2.1");
const SHA384: ObjectIdentifier = oid("2.16.840.1.101.3.4.2.2");
const SHA512: ObjectIdentifier = oid("2.16.840.1.101.3.4.2.3");
const AES128: ObjectIdentifier = oid("2.16.840.1.101.3.4.1.2");
const AES192: ObjectIdentifier = oid("2.16.840.1.101.3.4.1.22");
const AES256: ObjectIdentifier = oid("2.16.840.1.101.3.4.1.42");
const AES128_GCM: ObjectIdentifier = oid("2.16.840.1.101.3.4.1.6");
const AES192_GCM: ObjectIdentifier = oid("2.16.840.1.101.3.4.1.26");
const AES256_GCM: ObjectIdentifier = oid("2.16.840.1.101.3.4.1.46");
const AES128_WRAP: ObjectIdentifier = oid("2.16.840.1.101.3.4.1.5");
const AES192_WRAP: ObjectIdentifier = oid("2.16.840.1.101.3.4.1.25");
const AES256_WRAP: ObjectIdentifier = oid("2.16.840.1.101.3.4.1.45");
const DES3: ObjectIdentifier = oid("1.2.840.113549.3.7");
const CONTENT_TYPE: ObjectIdentifier = oid("1.2.840.113549.1.9.3");
const MESSAGE_DIGEST: ObjectIdentifier = oid("1.2.840.113549.1.9.4");
const SIGNING_TIME: ObjectIdentifier = oid("1.2.840.113549.1.9.5");
const EMAIL: ObjectIdentifier = oid("1.2.840.113549.1.9.1");
const COMMON_NAME: ObjectIdentifier = oid("2.5.4.3");
const P256: ObjectIdentifier = oid("1.2.840.10045.3.1.7");
const P384: ObjectIdentifier = oid("1.3.132.0.34");
const EC: ObjectIdentifier = oid("1.2.840.10045.2.1");
const ECDSA_SHA256: ObjectIdentifier = oid("1.2.840.10045.4.3.2");
const ECDSA_SHA384: ObjectIdentifier = oid("1.2.840.10045.4.3.3");
/// Accord de clé ECDH « éphémère-statique » (RFC 5753), selon l'empreinte de la dérivation.
const ECDH_SHA1: ObjectIdentifier = oid("1.3.133.16.840.63.0.2");
const ECDH_SHA256: ObjectIdentifier = oid("1.3.132.1.11.1");
const ECDH_SHA384: ObjectIdentifier = oid("1.3.132.1.11.2");
const ECDH_SHA512: ObjectIdentifier = oid("1.3.132.1.11.3");
const CAPABILITIES: ObjectIdentifier = oid("1.2.840.113549.1.9.15");
const FOR_MAIL: ObjectIdentifier = oid("1.3.6.1.5.5.7.3.4");
const FOR_ANYTHING: ObjectIdentifier = oid("2.5.29.37.0");
/// Certificats joints examinés au plus pour remonter à l'autorité.
const MAX_CHAIN: usize = 12;
/// Horloges mal réglées.
const LEEWAY: i64 = 3600;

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

fn secs(t: &x509_cert::time::Time) -> i64 {
    i64::try_from(t.to_unix_duration().as_secs()).unwrap_or(i64::MAX)
}

fn usage(c: &Certificate) -> Option<KeyUsage> {
    let found = c.tbs_certificate().get_extension::<KeyUsage>();
    found.ok().flatten().map(|(_, u)| u)
}

/// Sans l'extension, un certificat sert à tout ; avec, le courrier doit y figurer. Une extension
/// illisible vaut refus.
fn for_mail(c: &Certificate) -> bool {
    match c.tbs_certificate().get_extension::<ExtendedKeyUsage>() {
        Ok(None) => true,
        Ok(Some((_, u))) => u.0.iter().any(|o| *o == FOR_MAIL || *o == FOR_ANYTHING),
        Err(_) => false,
    }
}

fn can_sign(c: &Certificate) -> bool {
    for_mail(c) && usage(c).is_none_or(|u| u.digital_signature() || u.non_repudiation())
}

pub fn info(der: &[u8]) -> Result<KeyInfo> {
    let c = certificate(der)?;
    let tbs = c.tbs_certificate();
    let validity = tbs.validity();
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
        can_encrypt: public(&c).is_some_and(|k| {
            usage(&c).is_none_or(|u| match k {
                Public::Rsa(_) => u.key_encipherment(),
                Public::P256(_) | Public::P384(_) => u.key_agreement(),
            })
        }) && for_mail(&c)
            && secs(&validity.not_before) <= now + LEEWAY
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

/// Courbe et point d'une clé publique à courbe elliptique.
fn curve(c: &Certificate) -> Option<(ObjectIdentifier, &[u8])> {
    let spki = c.tbs_certificate().subject_public_key_info();
    let curve = spki.algorithm.parameters.as_ref()?.decode_as().ok()?;
    (spki.algorithm.oid == EC).then(|| (curve, spki.subject_public_key.raw_bytes()))
}

#[derive(PartialEq)]
enum Public {
    Rsa(PublicKey),
    P256(p256::PublicKey),
    P384(p384::PublicKey),
}

/// Clé publique d'un certificat, si l'on sait s'en servir. Un point hors de la courbe est refusé.
fn public(c: &Certificate) -> Option<Public> {
    match curve(c) {
        Some((P256, p)) => p256::PublicKey::from_sec1_bytes(p).ok().map(Public::P256),
        Some((P384, p)) => p384::PublicKey::from_sec1_bytes(p).ok().map(Public::P384),
        Some(_) => None,
        None => rsa_key(c).ok().map(Public::Rsa),
    }
}

enum Secret {
    Rsa(Box<PrivateKey>),
    P256(p256::SecretKey),
    P384(p384::SecretKey),
}

impl Secret {
    fn read(der: &[u8]) -> Option<Self> {
        if let Ok(k) = PrivateKey::from_pkcs8_der(der) {
            return Some(Self::Rsa(Box::new(k)));
        }
        if let Ok(k) = p256::SecretKey::from_pkcs8_der(der) {
            return Some(Self::P256(k));
        }
        p384::SecretKey::from_pkcs8_der(der).ok().map(Self::P384)
    }

    fn public(&self) -> Public {
        match self {
            Self::Rsa(k) => Public::Rsa(k.to_public_key()),
            Self::P256(k) => Public::P256(k.public_key()),
            Self::P384(k) => Public::P384(k.public_key()),
        }
    }

    /// Secret partagé avec le point envoyé par l'expéditeur.
    fn agree(&self, point: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
        let secret = match self {
            Self::Rsa(_) => return None,
            Self::P256(k) => {
                let other = p256::PublicKey::from_sec1_bytes(point).ok()?;
                p256::ecdh::diffie_hellman(k.to_nonzero_scalar(), other.as_affine())
                    .raw_secret_bytes()
                    .to_vec()
            }
            Self::P384(k) => {
                let other = p384::PublicKey::from_sec1_bytes(point).ok()?;
                p384::ecdh::diffie_hellman(k.to_nonzero_scalar(), other.as_affine())
                    .raw_secret_bytes()
                    .to_vec()
            }
        };
        Some(Zeroizing::new(secret))
    }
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
        let key = Secret::read(chain.key().as_der()).ok_or_else(|| {
            Error::invalid(
                "Clé non prise en charge : il faut du RSA, ou une courbe P-256 ou P-384.",
            )
        })?;
        // L'ordre de la chaîne n'est pas garanti : le bon certificat est celui de cette clé.
        let mine = Some(key.public());
        let mut certs: Vec<Vec<u8>> = chain.certs().iter().map(|c| c.as_der().to_vec()).collect();
        let own = certs
            .iter()
            .position(|c| certificate(c).is_ok_and(|c| public(&c) == mine))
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

    fn private(&self) -> Result<Secret> {
        let der = Zeroizing::new(BASE64_STANDARD.decode(&self.key).map_err(der_err)?);
        Secret::read(&der).ok_or_else(|| der_err(()))
    }

    /// Empreinte utilisée pour signer, telle qu'annoncée dans `multipart/signed`.
    pub fn micalg(&self) -> Result<&'static str> {
        Ok(match self.private()? {
            Secret::P384(_) => "sha-384",
            Secret::Rsa(_) | Secret::P256(_) => "sha-256",
        })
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

/// Chiffrements que ce logiciel sait lire, du préféré au moins bon : sans cette annonce, certains
/// correspondants se rabattent sur le 3DES (RFC 8551, § 2.5.2).
fn capabilities() -> Vec<AlgorithmIdentifierOwned> {
    [AES256, AES256_GCM, AES128_GCM, AES128]
        .map(|o| algorithm(o, false))
        .to_vec()
}

/// Signature détachée (`smime.p7s`).
pub fn sign(data: &[u8], id: &Identity) -> Result<Vec<u8>> {
    let own = certificate(&id.certificate()?)?;
    let private = id.private()?;
    let (digest_oid, sig_alg) = match &private {
        Secret::Rsa(_) => (SHA256, algorithm(RSA, true)),
        Secret::P256(_) => (SHA256, algorithm(ECDSA_SHA256, false)),
        Secret::P384(_) => (SHA384, algorithm(ECDSA_SHA384, false)),
    };
    let sum = |d: &[u8]| hash(digest_oid, d).ok_or_else(|| der_err(()));
    let digest = OctetString::new(sum(data)?).map_err(der_err)?;
    let now = std::time::SystemTime::now();
    let time = UtcTime::from_system_time(now).map_err(der_err)?;
    let attrs = SetOfVec::try_from(vec![
        one(CONTENT_TYPE, &DATA)?,
        one(SIGNING_TIME, &time)?,
        one(MESSAGE_DIGEST, &digest)?,
        one(CAPABILITIES, &capabilities())?,
    ])
    .map_err(der_err)?;
    let hash = sum(&attrs.to_der().map_err(der_err)?)?;
    let failed = || Error::invalid("La signature S/MIME a échoué.");
    let signature = match &private {
        Secret::Rsa(k) => k
            .sign_with_rng(&mut rand::rng(), Pkcs1v15Sign::new::<sha2::Sha256>(), &hash)
            .map_err(|_| failed())?,
        Secret::P256(k) => {
            let s: p256::ecdsa::Signature = p256::ecdsa::SigningKey::from(k)
                .sign_prehash(&hash)
                .map_err(|_| failed())?;
            s.to_der().as_bytes().to_vec()
        }
        Secret::P384(k) => {
            let s: p384::ecdsa::Signature = p384::ecdsa::SigningKey::from(k)
                .sign_prehash(&hash)
                .map_err(|_| failed())?;
            s.to_der().as_bytes().to_vec()
        }
    };
    let tbs = own.tbs_certificate();
    let info = SignerInfo {
        version: CmsVersion::V1,
        sid: SignerIdentifier::IssuerAndSerialNumber(IssuerAndSerialNumber {
            issuer: tbs.issuer().clone(),
            serial_number: tbs.serial_number().clone(),
        }),
        digest_alg: algorithm(digest_oid, false),
        signed_attrs: Some(attrs),
        signature_algorithm: sig_alg,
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
            digest_algorithms: SetOfVec::try_from(vec![algorithm(digest_oid, false)])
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

/// Informations mêlées à la dérivation (RFC 5753, § 7.2) : elles lient la clé à son usage.
#[derive(Sequence)]
struct SharedInfo {
    key_info: AlgorithmIdentifierOwned,
    #[asn1(context_specific = "0", tag_mode = "EXPLICIT", optional = "true")]
    entity: Option<OctetString>,
    #[asn1(context_specific = "2", tag_mode = "EXPLICIT")]
    size: OctetString,
}

/// Dérivation X9.63 : clé d'emballage tirée du secret partagé.
fn derive(
    scheme: ObjectIdentifier,
    secret: &[u8],
    wrap: &AlgorithmIdentifierOwned,
    ukm: Option<&OctetString>,
) -> Option<Zeroizing<Vec<u8>>> {
    let size: usize = match wrap.oid {
        AES128_WRAP => 16,
        AES192_WRAP => 24,
        AES256_WRAP => 32,
        _ => return None,
    };
    let bits = u32::try_from(size * 8).ok()?;
    let shared = SharedInfo {
        key_info: wrap.clone(),
        entity: ukm.cloned(),
        size: OctetString::new(bits.to_be_bytes().to_vec()).ok()?,
    }
    .to_der()
    .ok()?;
    let mut out = Zeroizing::new(vec![]);
    for n in 1u32.. {
        if out.len() >= size {
            break;
        }
        let mut block = Zeroizing::new(secret.to_vec());
        block.extend_from_slice(&n.to_be_bytes());
        block.extend_from_slice(&shared);
        match scheme {
            ECDH_SHA1 => out.extend_from_slice(&sha1::Sha1::digest(&block)),
            ECDH_SHA256 => out.extend_from_slice(&sha2::Sha256::digest(&block)),
            ECDH_SHA384 => out.extend_from_slice(&sha2::Sha384::digest(&block)),
            ECDH_SHA512 => out.extend_from_slice(&sha2::Sha512::digest(&block)),
            _ => return None,
        }
    }
    out.truncate(size);
    Some(out)
}

/// Clé du message emballée pour un certificat à courbe elliptique, avec une clé à usage unique.
fn agree_with(c: &Certificate, public: &Public, key: &[u8; 32]) -> Option<KeyAgreeRecipientInfo> {
    let rng = &mut rand::rng();
    let (once, scheme) = match public {
        Public::Rsa(_) => return None,
        Public::P256(_) => (
            Secret::P256(p256::SecretKey::generate_from_rng(rng)),
            ECDH_SHA256,
        ),
        Public::P384(_) => (
            Secret::P384(p384::SecretKey::generate_from_rng(rng)),
            ECDH_SHA384,
        ),
    };
    let point = match once.public() {
        Public::Rsa(_) => return None,
        Public::P256(k) => k.to_sec1_point(false).as_bytes().to_vec(),
        Public::P384(k) => k.to_sec1_point(false).as_bytes().to_vec(),
    };
    let wrap = algorithm(AES256_WRAP, false);
    let secret = once.agree(curve(c)?.1)?;
    let kek = derive(scheme, &secret, &wrap, None)?;
    let mut sealed = [0u8; 40];
    aes_kw::KwAes256::new_from_slice(&kek)
        .ok()?
        .wrap_key(key, &mut sealed)
        .ok()?;
    let tbs = c.tbs_certificate();
    Some(KeyAgreeRecipientInfo {
        version: CmsVersion::V3,
        originator: OriginatorIdentifierOrKey::OriginatorKey(OriginatorPublicKey {
            algorithm: algorithm(EC, false),
            public_key: BitString::from_bytes(&point).ok()?,
        }),
        ukm: None,
        key_enc_alg: AlgorithmIdentifierOwned {
            oid: scheme,
            parameters: Some(Any::from_der(&wrap.to_der().ok()?).ok()?),
        },
        recipient_enc_keys: vec![RecipientEncryptedKey {
            rid: KeyAgreeRecipientIdentifier::IssuerAndSerialNumber(IssuerAndSerialNumber {
                issuer: tbs.issuer().clone(),
                serial_number: tbs.serial_number().clone(),
            }),
            enc_key: OctetString::new(sealed.to_vec()).ok()?,
        }],
    })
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
        let public = public(&c).ok_or_else(fail)?;
        let Public::Rsa(rsa) = &public else {
            let one = agree_with(&c, &public, &key).ok_or_else(fail)?;
            infos.push(RecipientInfo::Kari(one));
            continue;
        };
        let wrapped = rsa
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
    // La version 0 n'admet que l'ancien mode de transport de clé (RFC 5652, § 6.1).
    let version = if infos.iter().all(|i| matches!(i, RecipientInfo::Ktri(_))) {
        CmsVersion::V0
    } else {
        CmsVersion::V2
    };
    let mut set = SetOfVec::new();
    for i in infos {
        // Deux adresses peuvent partager un certificat.
        let _ = set.insert(i);
    }
    let iv = OctetString::new(iv.to_vec()).map_err(der_err)?;
    wrap(
        ENVELOPED,
        &EnvelopedData {
            version,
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

fn read(der: &[u8], enveloped: bool) -> Result<ContentInfo> {
    let der = ber::to_der(der, enveloped).ok_or_else(|| der_err(()))?;
    ContentInfo::from_der(&der).map_err(der_err)
}

fn open_signed(der: &[u8]) -> Result<SignedData> {
    let c = read(der, false)?;
    if c.content_type != SIGNED {
        return Err(der_err(()));
    }
    c.content.decode_as().map_err(der_err)
}

/// `true` si ce contenu CMS est signé et non chiffré (les deux portent le même type MIME).
pub fn is_signed(der: &[u8]) -> bool {
    read(der, false).is_ok_and(|c| c.content_type == SIGNED)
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

fn unsupported() -> Error {
    Error::invalid("Chiffrement S/MIME non pris en charge.")
}

/// Même message pour toute panne de déchiffrement : ne rien apprendre à un attaquant.
fn broken() -> Error {
    Error::invalid("Ce message chiffré est endommagé.")
}

fn transported(k: &KeyTransRecipientInfo, private: &PrivateKey) -> Result<Zeroizing<Vec<u8>>> {
    let data = k.enc_key.as_bytes();
    let rng = &mut rand::rng();
    let key = match k.key_enc_alg.oid {
        RSA => private.decrypt_blinded(rng, Pkcs1v15Encrypt, data),
        // L'empreinte utilisée n'est pas toujours annoncée clairement : les deux usuelles.
        RSA_OAEP => private
            .decrypt_blinded(rng, Oaep::<sha2::Sha256>::new(), data)
            .or_else(|_| {
                private.decrypt_blinded(&mut rand::rng(), Oaep::<sha1::Sha1>::new(), data)
            }),
        _ => return Err(unsupported()),
    };
    key.map(Zeroizing::new).map_err(|_| broken())
}

fn agreed(
    k: &KeyAgreeRecipientInfo,
    sealed: &OctetString,
    private: &Secret,
) -> Result<Zeroizing<Vec<u8>>> {
    let OriginatorIdentifierOrKey::OriginatorKey(from) = &k.originator else {
        return Err(unsupported());
    };
    let params = k.key_enc_alg.parameters.as_ref().ok_or_else(unsupported)?;
    let wrap: AlgorithmIdentifierOwned = params.decode_as().map_err(der_err)?;
    let secret = private
        .agree(from.public_key.raw_bytes())
        .ok_or_else(broken)?;
    let kek = derive(k.key_enc_alg.oid, &secret, &wrap, k.ukm.as_ref()).ok_or_else(unsupported)?;
    let sealed = sealed.as_bytes();
    let mut key = Zeroizing::new(vec![0u8; sealed.len().saturating_sub(aes_kw::IV_LEN)]);
    macro_rules! unwrap {
        ($kw:ty) => {
            <$kw>::new_from_slice(&kek)
                .map_err(|_| broken())?
                .unwrap_key(sealed, &mut key)
                .map_err(|_| broken())?
        };
    }
    match wrap.oid {
        AES128_WRAP => unwrap!(aes_kw::KwAes128),
        AES192_WRAP => unwrap!(aes_kw::KwAes192),
        AES256_WRAP => unwrap!(aes_kw::KwAes256),
        _ => return Err(unsupported()),
    };
    Ok(key)
}

/// Clé du message, ouverte avec le premier de nos certificats qui figure parmi les destinataires.
fn content_key(to: &RecipientInfos, mine: &[Identity]) -> Result<Zeroizing<Vec<u8>>> {
    for id in mine {
        let c = certificate(&id.certificate()?)?;
        for r in to.0.iter() {
            match r {
                RecipientInfo::Ktri(k) if same_id(&k.rid, &c) => {
                    let Secret::Rsa(private) = id.private()? else {
                        return Err(broken());
                    };
                    return transported(k, &private);
                }
                RecipientInfo::Kari(k) => {
                    let own = k.recipient_enc_keys.iter().find(|e| match &e.rid {
                        KeyAgreeRecipientIdentifier::IssuerAndSerialNumber(i) => {
                            let tbs = c.tbs_certificate();
                            i.serial_number == *tbs.serial_number() && i.issuer == *tbs.issuer()
                        }
                        KeyAgreeRecipientIdentifier::RKeyId(i) => {
                            key_id(&c).is_some_and(|x| x.0 == i.subject_key_identifier.0)
                        }
                    });
                    if let Some(e) = own {
                        return agreed(k, &e.enc_key, &id.private()?);
                    }
                }
                _ => {}
            }
        }
    }
    Err(Error::invalid(
        "Aucun de vos certificats n'ouvre ce message.",
    ))
}

/// Paramètres d'AES-GCM (RFC 5084). Sans indication, le sceau fait 12 octets.
#[derive(Sequence)]
struct GcmParameters {
    nonce: OctetString,
    #[asn1(default = "short_tag")]
    tag: u8,
}

fn short_tag() -> u8 {
    12
}

pub fn decrypt(der: &[u8], mine: &[Identity]) -> Result<Vec<u8>> {
    let c = read(der, true)?;
    match c.content_type {
        ENVELOPED => decrypt_cbc(&c.content.decode_as().map_err(der_err)?, mine),
        AUTH_ENVELOPED => decrypt_gcm(&c.content.decode_as().map_err(der_err)?, mine),
        _ => Err(der_err(())),
    }
}

fn decrypt_cbc(e: &EnvelopedData, mine: &[Identity]) -> Result<Vec<u8>> {
    let key = content_key(&e.recip_infos, mine)?;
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
        _ => Err(unsupported()),
    }
}

/// Chiffrement authentifié (RFC 5083) : un message modifié en route est refusé.
fn decrypt_gcm(e: &AuthEnvelopedData, mine: &[Identity]) -> Result<Vec<u8>> {
    use aes_gcm::{
        AesGcm, Nonce,
        aead::consts::{U12, U13, U14, U15, U16},
    };
    let key = content_key(&e.recip_infos, mine)?;
    let c = &e.auth_encrypted_content_info;
    let params = c.content_enc_alg.parameters.as_ref().ok_or_else(broken)?;
    let params: GcmParameters = params.decode_as().map_err(|_| broken())?;
    let nonce = <&Nonce<U12>>::try_from(params.nonce.as_bytes()).map_err(|_| unsupported())?;
    let mac = e.mac.as_bytes();
    // Un sceau plus court que promis serait plus facile à deviner.
    if mac.len() != usize::from(params.tag) {
        return Err(broken());
    }
    let mut body = c
        .encrypted_content
        .as_ref()
        .ok_or_else(broken)?
        .as_bytes()
        .to_vec();
    body.extend_from_slice(mac);
    let aad = match &e.auth_attrs {
        Some(a) => a.to_der().map_err(der_err)?,
        None => vec![],
    };
    let sealed = Payload {
        msg: &body,
        aad: &aad,
    };
    macro_rules! open {
        ($cipher:ty, $tag:ty) => {
            AesGcm::<$cipher, U12, $tag>::new_from_slice(&key)
                .map_err(|_| broken())?
                .decrypt(nonce, sealed)
                .map_err(|_| broken())
        };
        ($cipher:ty) => {
            match params.tag {
                12 => open!($cipher, U12),
                13 => open!($cipher, U13),
                14 => open!($cipher, U14),
                15 => open!($cipher, U15),
                16 => open!($cipher, U16),
                _ => Err(unsupported()),
            }
        };
    }
    match c.content_enc_alg.oid {
        AES128_GCM => open!(aes::Aes128),
        AES192_GCM => open!(aes::Aes192),
        AES256_GCM => open!(aes::Aes256),
        _ => Err(unsupported()),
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
    match curve(c) {
        Some((P256, point)) => p256::ecdsa::VerifyingKey::from_sec1_bytes(point).is_ok_and(|k| {
            p256::ecdsa::Signature::from_der(sig)
                .is_ok_and(|s| k.verify_prehash(digest, &s).is_ok())
        }),
        Some((P384, point)) => p384::ecdsa::VerifyingKey::from_sec1_bytes(point).is_ok_and(|k| {
            p384::ecdsa::Signature::from_der(sig)
                .is_ok_and(|s| k.verify_prehash(digest, &s).is_ok())
        }),
        _ => false,
    }
}

/// Certificat d'un signataire, et ceux joints au message pour remonter à son autorité.
pub struct Signer {
    pub der: Vec<u8>,
    pub others: Vec<Vec<u8>>,
}

/// Vérifie une signature. `data` : le texte signé s'il voyage à part. Renvoie le verdict, le
/// signataire et le texte contenu dans la signature, s'il y est.
pub fn verify(der: &[u8], data: Option<&[u8]>) -> Result<(Verdict, Option<Signer>, Vec<u8>)> {
    let s = open_signed(der)?;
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
            // Une signature porte sur les attributs, ou à défaut sur le texte. Présenter les
            // attributs d'un vrai message comme un texte ferait valider ce que nul n'a écrit.
            None if SetOfVec::<Attribute>::from_der(content).is_ok() => continue,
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
            let early = secs(&c.tbs_certificate().validity().not_before) > at + LEEWAY;
            verdict = if early || k.expires.is_some_and(|e| e < at) {
                Verdict::Expired(k)
            } else if !can_sign(c) {
                Verdict::Misused(k)
            } else {
                Verdict::Good(k)
            };
            cert = Some(Signer {
                der: raw,
                others: certs
                    .iter()
                    .filter(|x| *x != c)
                    .take(MAX_CHAIN)
                    .filter_map(|x| x.to_der().ok())
                    .collect(),
            });
            break;
        }
    }
    Ok((verdict, cert, inner))
}
