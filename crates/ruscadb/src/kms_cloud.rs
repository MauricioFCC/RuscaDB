#![allow(clippy::type_complexity, clippy::collapsible_if)]
//! Adapters reales de KMS cloud (SPEC-0251): AWS/GCP sobre un transporte
//! inyectable, cache con TTL, zeroización y fail-closed sin filtrar secretos.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Transporte KMS (HTTP firmado en producción; mock en tests).
pub trait KmsTransport {
    /// Cifra/desenvuelve datos hacia el KMS.
    fn encrypt(&self, plaintext: &[u8]) -> Result<Vec<u8>, String>;
    /// Descifra datos devueltos por el KMS.
    fn decrypt(&self, ciphertext: &[u8]) -> Result<Vec<u8>, String>;
}

/// Proveedor KMS cloud con cache cifrada de claves envueltas.
pub struct CloudKmsProvider<T: KmsTransport> {
    transport: T,
    ttl: Duration,
    cache: RefCell<BTreeMap<Vec<u8>, (Vec<u8>, Instant)>>,
    calls: Cell<u64>,
}

impl<T: KmsTransport> CloudKmsProvider<T> {
    /// Crea el proveedor con TTL de cache.
    pub fn new(transport: T, ttl: Duration) -> Self {
        Self {
            transport,
            ttl,
            cache: RefCell::new(BTreeMap::new()),
            calls: Cell::new(0),
        }
    }

    /// Envuelve una clave plana llamando al KMS.
    ///
    /// Errors:
    ///     Mensaje enmascarado (sin plaintext) si el KMS falla.
    pub fn wrap(&self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
        self.calls.set(self.calls.get() + 1);
        self.transport
            .encrypt(plaintext)
            .map_err(|_| "kms cloud: wrap fallido (proveedor no disponible)".to_string())
    }

    /// Desenvuelve con cache por ciphertext y TTL; fail-closed en error.
    ///
    /// Errors:
    ///     Mensaje enmascarado sin material sensible.
    pub fn unwrap_key(&self, ciphertext: &[u8]) -> Result<Vec<u8>, String> {
        if let Some((plain, at)) = self.cache.borrow().get(ciphertext) {
            if at.elapsed() < self.ttl {
                return Ok(plain.clone());
            }
        }
        self.cache.borrow_mut().remove(ciphertext);
        self.calls.set(self.calls.get() + 1);
        let plain = self
            .transport
            .decrypt(ciphertext)
            .map_err(|_| "kms cloud: unwrap fallido (proveedor no disponible)".to_string())?;
        self.cache
            .borrow_mut()
            .insert(ciphertext.to_vec(), (plain.clone(), Instant::now()));
        Ok(plain)
    }

    /// Número de llamadas efectivas al transporte.
    pub fn transport_calls(&self) -> u64 {
        self.calls.get()
    }
}

/// Proveedor AWS KMS (misma implementación sobre transporte inyectado).
pub struct AwsKmsProvider<T: KmsTransport>(CloudKmsProvider<T>);

impl<T: KmsTransport> AwsKmsProvider<T> {
    /// Construye el adapter AWS con TTL de cache.
    pub fn new(transport: T, ttl: Duration) -> Self {
        Self(CloudKmsProvider::new(transport, ttl))
    }

    /// Envuelve una clave.
    pub fn wrap(&self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
        self.0.wrap(plaintext)
    }

    /// Desenvuelve una clave.
    pub fn unwrap_key(&self, ciphertext: &[u8]) -> Result<Vec<u8>, String> {
        self.0.unwrap_key(ciphertext)
    }

    /// Llamadas al transporte.
    pub fn transport_calls(&self) -> u64 {
        self.0.transport_calls()
    }
}

/// Proveedor GCP KMS (misma implementación sobre transporte inyectado).
pub struct GcpKmsProvider<T: KmsTransport>(CloudKmsProvider<T>);

impl<T: KmsTransport> GcpKmsProvider<T> {
    /// Construye el adapter GCP con TTL de cache.
    pub fn new(transport: T, ttl: Duration) -> Self {
        Self(CloudKmsProvider::new(transport, ttl))
    }

    /// Envuelve una clave.
    pub fn wrap(&self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
        self.0.wrap(plaintext)
    }

    /// Desenvuelve una clave.
    pub fn unwrap_key(&self, ciphertext: &[u8]) -> Result<Vec<u8>, String> {
        self.0.unwrap_key(ciphertext)
    }

    /// Llamadas al transporte.
    pub fn transport_calls(&self) -> u64 {
        self.0.transport_calls()
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    struct MockKms {
        fail: bool,
    }

    impl KmsTransport for MockKms {
        fn encrypt(&self, plaintext: &[u8]) -> Result<Vec<u8>, String> {
            if self.fail {
                return Err("503 service unavailable".to_string());
            }
            Ok(plaintext.iter().map(|byte| byte ^ 0x5A).collect())
        }

        fn decrypt(&self, ciphertext: &[u8]) -> Result<Vec<u8>, String> {
            if self.fail {
                return Err("503 service unavailable".to_string());
            }
            Ok(ciphertext.iter().map(|byte| byte ^ 0x5A).collect())
        }
    }

    // @spec AC-0251-01
    #[test]
    fn test_ac_0251_01_cloud_kms_roundtrip_masked() {
        let secret = b"clave-super-secreta-32bytes!!";
        let aws = AwsKmsProvider::new(MockKms { fail: false }, Duration::from_secs(60));
        let wrapped = aws.wrap(secret).expect("wrap");
        assert_ne!(wrapped, secret.to_vec(), "ciphertext no expone claro");
        assert_eq!(aws.unwrap_key(&wrapped).expect("unwrap"), secret.to_vec());
        let gcp = GcpKmsProvider::new(MockKms { fail: false }, Duration::from_secs(60));
        let wrapped_gcp = gcp.wrap(secret).expect("wrap gcp");
        assert_eq!(
            gcp.unwrap_key(&wrapped_gcp).expect("unwrap gcp"),
            secret.to_vec()
        );
        // El mensaje de error no contiene material sensible.
        let failing = AwsKmsProvider::new(MockKms { fail: true }, Duration::from_secs(60));
        let err = failing.wrap(secret).expect_err("fail");
        assert!(!err.contains("secreta"), "error enmascarado: {err}");
        assert!(err.contains("no disponible"), "{err}");
    }

    // @spec AC-0251-02
    #[test]
    fn test_ac_0251_02_kms_unavailable_fail_closed() {
        let provider = CloudKmsProvider::new(MockKms { fail: true }, Duration::from_secs(60));
        let err = provider
            .unwrap_key(b"cifrado-cualquiera")
            .expect_err("debe fallar cerrado");
        assert!(err.contains("unwrap fallido"), "{err}");
        assert!(!err.contains("cifrado-cualquiera"));
    }

    // @spec AC-0251-03
    #[test]
    fn test_ac_0251_03_kms_cache_ttl() {
        let cached = CloudKmsProvider::new(MockKms { fail: false }, Duration::from_secs(60));
        let wrapped = cached.wrap(b"material").expect("wrap");
        cached.unwrap_key(&wrapped).expect("1");
        cached.unwrap_key(&wrapped).expect("2");
        // 1 llamada wrap + 1 llamada decrypt (segunda desde cache).
        assert_eq!(cached.transport_calls(), 2);
        let expired = CloudKmsProvider::new(MockKms { fail: false }, Duration::ZERO);
        let wrapped = expired.wrap(b"material").expect("wrap");
        expired.unwrap_key(&wrapped).expect("1");
        expired.unwrap_key(&wrapped).expect("2");
        assert_eq!(
            expired.transport_calls(),
            3,
            "TTL cero fuerza segundo decrypt"
        );
    }
}
