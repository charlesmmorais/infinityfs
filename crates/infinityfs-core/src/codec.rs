//! Formato dos blocos armazenados no backend.
//!
//! ```text
//! MAGIC "IFS1" (4) | FLAGS (1) | [NONCE (12) se cifrado] | PAYLOAD
//! ```
//!
//! * bit 0 de FLAGS: payload comprimido com zstd
//! * bit 1 de FLAGS: payload cifrado com AES-256-GCM
//!
//! A ordem é comprimir → cifrar (dado cifrado não comprime). O AAD do GCM é o
//! identificador remoto do bloco, então trocar um bloco por outro no provedor
//! é detectado na decifragem.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha2::{Digest, Sha256};

use crate::keys::MasterKey;
use crate::{Error, Result};

pub const MAGIC: &[u8; 4] = b"IFS1";
const FLAG_COMPRESSED: u8 = 0x01;
const FLAG_ENCRYPTED: u8 = 0x02;
const NONCE_LEN: usize = 12;
const HEADER_LEN: usize = 5;

pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

pub struct ChunkCodec {
    cipher: Option<Aes256Gcm>,
    id_key: Option<[u8; 32]>,
    compression_level: Option<i32>,
}

impl ChunkCodec {
    /// `key = None` desativa a criptografia; `compression_level = None` desativa a compressão.
    pub fn new(key: Option<&MasterKey>, compression_level: Option<i32>) -> Self {
        let cipher = key.map(|k| Aes256Gcm::new_from_slice(k.as_bytes()).expect("chave de 32 bytes"));
        // Subchave separada para os nomes dos blocos, derivada da chave mestra.
        let id_key = key.map(|k| {
            let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(k.as_bytes()).expect("hmac");
            mac.update(b"infinityfs/chunk-id");
            let out: [u8; 32] = mac.finalize().into_bytes().into();
            out
        });
        Self { cipher, id_key, compression_level }
    }

    pub fn encrypted(&self) -> bool {
        self.cipher.is_some()
    }

    /// Nome remoto de um bloco a partir do hash do conteúdo.
    ///
    /// Com criptografia é um HMAC, para que o provedor não consiga confirmar
    /// se você guarda um arquivo conhecido comparando hashes.
    pub fn chunk_id(&self, plain_hash: &str) -> String {
        match &self.id_key {
            None => plain_hash.to_owned(),
            Some(k) => {
                let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(k).expect("hmac");
                mac.update(plain_hash.as_bytes());
                hex::encode(mac.finalize().into_bytes())
            }
        }
    }

    pub fn encode(&self, data: &[u8], chunk_id: &str) -> Result<Vec<u8>> {
        let mut flags = 0u8;
        let compressed = match self.compression_level {
            Some(level) => Some(zstd::bulk::compress(data, level).map_err(Error::Io)?),
            None => None,
        };
        // Só usa a versão comprimida se ela realmente for menor.
        let payload: &[u8] = match &compressed {
            Some(c) if c.len() < data.len() => {
                flags |= FLAG_COMPRESSED;
                c
            }
            _ => data,
        };

        let mut out = Vec::with_capacity(HEADER_LEN + NONCE_LEN + payload.len() + 16);
        out.extend_from_slice(MAGIC);

        match &self.cipher {
            None => {
                out.push(flags);
                out.extend_from_slice(payload);
            }
            Some(cipher) => {
                flags |= FLAG_ENCRYPTED;
                let mut nonce = [0u8; NONCE_LEN];
                rand::thread_rng().fill_bytes(&mut nonce);
                let ct = cipher
                    .encrypt(Nonce::from_slice(&nonce), Payload { msg: payload, aad: chunk_id.as_bytes() })
                    .map_err(|_| Error::Integrity("falha ao cifrar bloco".into()))?;
                out.push(flags);
                out.extend_from_slice(&nonce);
                out.extend_from_slice(&ct);
            }
        }
        Ok(out)
    }

    /// Decodifica um bloco. `expected_size` limita a descompressão (proteção
    /// contra blocos maliciosos que expandem demais).
    pub fn decode(&self, blob: &[u8], chunk_id: &str, expected_size: usize) -> Result<Vec<u8>> {
        if blob.len() < HEADER_LEN || &blob[..4] != MAGIC {
            return Err(Error::Integrity("cabeçalho de bloco inválido".into()));
        }
        let flags = blob[4];
        let mut payload = blob[HEADER_LEN..].to_vec();

        if flags & FLAG_ENCRYPTED != 0 {
            let cipher = self
                .cipher
                .as_ref()
                .ok_or_else(|| Error::Integrity("bloco cifrado, mas o repositório não tem chave".into()))?;
            if payload.len() < NONCE_LEN {
                return Err(Error::Integrity("bloco cifrado truncado".into()));
            }
            let (nonce, ct) = payload.split_at(NONCE_LEN);
            payload = cipher
                .decrypt(Nonce::from_slice(nonce), Payload { msg: ct, aad: chunk_id.as_bytes() })
                .map_err(|_| Error::Integrity("falha na autenticação do bloco (dado adulterado ou chave errada)".into()))?;
        } else if self.cipher.is_some() {
            return Err(Error::Integrity("bloco sem criptografia num repositório cifrado".into()));
        }

        if flags & FLAG_COMPRESSED != 0 {
            payload = zstd::bulk::decompress(&payload, expected_size).map_err(Error::Io)?;
        }
        Ok(payload)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> MasterKey {
        MasterKey::from_bytes([7u8; 32])
    }

    #[test]
    fn roundtrip_encrypted_compressed() {
        let k = key();
        let codec = ChunkCodec::new(Some(&k), Some(3));
        let data = b"abc".repeat(10_000);
        let id = codec.chunk_id(&sha256_hex(&data));
        let blob = codec.encode(&data, &id).unwrap();
        assert!(blob.len() < data.len());
        assert_eq!(codec.decode(&blob, &id, data.len()).unwrap(), data);
    }

    #[test]
    fn roundtrip_plain() {
        let codec = ChunkCodec::new(None, None);
        let data = b"hello".to_vec();
        let blob = codec.encode(&data, "x").unwrap();
        assert_eq!(codec.decode(&blob, "x", data.len()).unwrap(), data);
    }

    #[test]
    fn tamper_detected() {
        let k = key();
        let codec = ChunkCodec::new(Some(&k), None);
        let mut blob = codec.encode(b"secret data", "id1").unwrap();
        let last = blob.len() - 1;
        blob[last] ^= 0xff;
        assert!(matches!(codec.decode(&blob, "id1", 11), Err(Error::Integrity(_))));
    }

    #[test]
    fn swapped_chunk_detected() {
        let k = key();
        let codec = ChunkCodec::new(Some(&k), None);
        let blob = codec.encode(b"data", "id-a").unwrap();
        assert!(codec.decode(&blob, "id-b", 4).is_err());
    }

    #[test]
    fn chunk_id_hides_hash() {
        let k = key();
        let codec = ChunkCodec::new(Some(&k), None);
        let h = sha256_hex(b"x");
        assert_ne!(codec.chunk_id(&h), h);
        assert_eq!(ChunkCodec::new(None, None).chunk_id(&h), h);
    }
}
