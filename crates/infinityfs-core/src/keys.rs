//! Derivação e verificação da chave mestra.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use rand::RngCore;
use scrypt::{scrypt, Params};

use crate::{Error, Result};

pub const KEY_LEN: usize = 32;
pub const SALT_LEN: usize = 16;

const VERIFIER_PLAINTEXT: &[u8] = b"infinityfs-key-check-v1";
const VERIFIER_AAD: &[u8] = b"infinityfs/verifier";

/// Chave mestra de 256 bits. Zera a memória ao ser descartada.
pub struct MasterKey([u8; KEY_LEN]);

impl MasterKey {
    pub fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; KEY_LEN] {
        &self.0
    }

    /// Deriva a chave da senha com scrypt (N=2^15, r=8, p=1).
    pub fn derive(passphrase: &str, salt: &[u8]) -> Result<Self> {
        let params = Params::new(15, 8, 1, KEY_LEN).map_err(|e| Error::Config(e.to_string()))?;
        let mut out = [0u8; KEY_LEN];
        scrypt(passphrase.as_bytes(), salt, &params, &mut out).map_err(|e| Error::Config(e.to_string()))?;
        Ok(Self(out))
    }

    /// Produz um verificador cifrado que permite detectar uma senha errada
    /// antes de tentar decifrar qualquer bloco.
    pub fn make_verifier(&self) -> Vec<u8> {
        let cipher = Aes256Gcm::new_from_slice(&self.0).expect("chave de 32 bytes");
        let mut nonce = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce);
        let ct = cipher
            .encrypt(Nonce::from_slice(&nonce), Payload { msg: VERIFIER_PLAINTEXT, aad: VERIFIER_AAD })
            .expect("cifragem AES-GCM");
        let mut out = nonce.to_vec();
        out.extend_from_slice(&ct);
        out
    }

    pub fn check_verifier(&self, verifier: &[u8]) -> Result<()> {
        if verifier.len() < 12 {
            return Err(Error::WrongPassphrase);
        }
        let cipher = Aes256Gcm::new_from_slice(&self.0).expect("chave de 32 bytes");
        let (nonce, ct) = verifier.split_at(12);
        match cipher.decrypt(Nonce::from_slice(nonce), Payload { msg: ct, aad: VERIFIER_AAD }) {
            Ok(pt) if pt == VERIFIER_PLAINTEXT => Ok(()),
            _ => Err(Error::WrongPassphrase),
        }
    }
}

impl Drop for MasterKey {
    fn drop(&mut self) {
        for b in self.0.iter_mut() {
            // write_volatile impede que o compilador elimine a limpeza
            unsafe { std::ptr::write_volatile(b, 0) };
        }
    }
}

pub fn random_salt() -> [u8; SALT_LEN] {
    let mut salt = [0u8; SALT_LEN];
    rand::thread_rng().fill_bytes(&mut salt);
    salt
}
