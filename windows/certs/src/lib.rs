//! Demande à Windows si un certificat S/MIME vient d'une autorité reconnue.
#![cfg(windows)]

use std::ptr::{null, null_mut};

use pocketmail_core::{crypto::issuers::Issuers, model::Authority};
use windows_sys::Win32::Security::Cryptography::*;

/// Magasin de certificats de Windows.
pub struct System;

/// Attente au plus d'une autorité muette, en millisecondes.
const PATIENCE: u32 = 6_000;

struct Memory(HCERTSTORE);

impl Drop for Memory {
    fn drop(&mut self) {
        // SAFETY: magasin ouvert par `Memory::new` et fermé une seule fois.
        unsafe { CertCloseStore(self.0, 0) };
    }
}

impl Memory {
    /// Magasin temporaire avec les certificats joints au message.
    fn new(certs: &[Vec<u8>]) -> Option<Self> {
        // SAFETY: un magasin en mémoire n'attend aucun paramètre.
        let store = unsafe {
            CertOpenStore(
                CERT_STORE_PROV_MEMORY,
                0,
                0,
                CERT_STORE_CREATE_NEW_FLAG,
                null(),
            )
        };
        if store.is_null() {
            return None;
        }
        let store = Self(store);
        for c in certs {
            let Ok(len) = u32::try_from(c.len()) else {
                continue;
            };
            // SAFETY: `c` couvre `len` octets ; Windows les copie. Un certificat refusé est ignoré.
            unsafe {
                CertAddEncodedCertificateToStore(
                    store.0,
                    X509_ASN_ENCODING,
                    c.as_ptr(),
                    len,
                    CERT_STORE_ADD_ALWAYS,
                    null_mut(),
                )
            };
        }
        Some(store)
    }
}

struct Leaf(*const CERT_CONTEXT);

impl Drop for Leaf {
    fn drop(&mut self) {
        // SAFETY: contexte créé par `Leaf::new` et libéré une seule fois.
        unsafe { CertFreeCertificateContext(self.0) };
    }
}

impl Leaf {
    fn new(der: &[u8]) -> Option<Self> {
        let len = u32::try_from(der.len()).ok()?;
        // SAFETY: `der` couvre `len` octets ; Windows les copie.
        let ctx = unsafe { CertCreateCertificateContext(X509_ASN_ENCODING, der.as_ptr(), len) };
        (!ctx.is_null()).then_some(Self(ctx))
    }
}

/// Défauts relevés par Windows en remontant la chaîne ; 0 : aucun.
fn faults(leaf: &Leaf, others: &Memory, flags: u32) -> Option<u32> {
    let mut usage = szOID_PKIX_KP_EMAIL_PROTECTION.cast_mut();
    let para = CERT_CHAIN_PARA {
        cbSize: u32::try_from(size_of::<CERT_CHAIN_PARA>()).ok()?,
        RequestedUsage: CERT_USAGE_MATCH {
            dwType: USAGE_MATCH_TYPE_AND,
            Usage: CTL_USAGE {
                cUsageIdentifier: 1,
                rgpszUsageIdentifier: &raw mut usage,
            },
        },
        dwUrlRetrievalTimeout: PATIENCE,
        ..Default::default()
    };
    let mut chain: *mut CERT_CHAIN_CONTEXT = null_mut();
    // SAFETY: tous les pointeurs désignent des valeurs vivantes jusqu'à la fin de l'appel.
    let done = unsafe {
        CertGetCertificateChain(
            null_mut(),
            leaf.0,
            null(),
            others.0,
            &raw const para,
            flags,
            null(),
            &raw mut chain,
        )
    };
    if done == 0 || chain.is_null() {
        return None;
    }
    // SAFETY: l'appel a réussi : la chaîne est valable jusqu'à sa libération, juste après.
    let status = unsafe { (*chain).TrustStatus.dwErrorStatus };
    // SAFETY: chaîne obtenue ci-dessus, libérée une seule fois.
    unsafe { CertFreeCertificateChain(chain) };
    Some(status)
}

impl Issuers for System {
    fn check(&self, leaf: &[u8], others: &[Vec<u8>], online: bool) -> Authority {
        let (Some(leaf), Some(others)) = (Leaf::new(leaf), Memory::new(others)) else {
            return Authority::Unchecked;
        };
        // D'abord sans réseau : les adresses à consulter sont écrites dans le certificat, donc par
        // l'expéditeur. Les suivre avant d'avoir reconnu l'autorité lui dirait que le mail est lu.
        match faults(&leaf, &others, CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL) {
            None => return Authority::Unchecked,
            Some(0) => {}
            Some(_) => return Authority::Unknown,
        }
        if !online {
            return Authority::Recognized;
        }
        match faults(
            &leaf,
            &others,
            CERT_CHAIN_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT,
        ) {
            Some(0) => Authority::Recognized,
            Some(f) if f & CERT_TRUST_IS_REVOKED != 0 => Authority::Revoked,
            _ => Authority::Unreachable,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Une racine de Windows est reconnue, le même certificat abîmé ne l'est pas.
    #[test]
    fn windows_answers() {
        assert_eq!(System.check(b"rien", &[], false), Authority::Unchecked);
        // SAFETY: nom de magasin terminé par un zéro, énumération puis fermeture normales.
        let roots: Vec<Vec<u8>> = unsafe {
            let name: Vec<u16> = "ROOT\0".encode_utf16().collect();
            let store = CertOpenSystemStoreW(0, name.as_ptr());
            let (mut at, mut out) = (null::<CERT_CONTEXT>(), vec![]);
            loop {
                at = CertEnumCertificatesInStore(store, at);
                if at.is_null() {
                    break;
                }
                let c = &*at;
                out.push(
                    std::slice::from_raw_parts(c.pbCertEncoded, c.cbCertEncoded as usize).to_vec(),
                );
            }
            CertCloseStore(store, 0);
            out
        };
        let good = roots
            .iter()
            .find(|r| System.check(r, &[], false) == Authority::Recognized);
        let Some(mut bad) = good.cloned() else {
            panic!("aucune racine pour le courrier");
        };
        // Dernier octet de la signature : le certificat reste lisible, mais n'est plus le même.
        if let Some(last) = bad.last_mut() {
            *last ^= 1;
        }
        assert_eq!(System.check(&bad, &[], false), Authority::Unknown);
    }
}
