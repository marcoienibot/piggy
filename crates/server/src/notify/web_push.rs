//! How a message gets to a browser: RFC 8030 sends it to a push service, which only passes it on. RFC 8291 encrypts it so
//! that nobody but the browser can read it, and RFC 8292 (VAPID) says who sends it.

use anyhow::ensure;
use aws_lc_rs::{
    aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    agreement::{ECDH_P256, PrivateKey, UnparsedPublicKey, agree},
    error::Unspecified,
    hkdf::{HKDF_SHA256, KeyType, Prk, Salt},
    rand::{self, SystemRandom},
    signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair},
};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD as BASE64};
use serde_json::json;
use url::Url;

use crate::config::is_secure;

/// In bytes. The longest known ones have about 500.
const MAX_ENDPOINT: usize = 2_000;
/// In bytes. Push services have to take so much, and most take no more.
const MAX_BODY: usize = 4_096;
/// How long a signature counts, in seconds. A day is the most that is allowed.
const SIGNATURE_LIFETIME: i64 = 12 * 60 * 60;

/// What a browser gives to those who may send messages to it.
pub struct Target {
    pub endpoint: Url,
    pub p256dh: Vec<u8>,
    pub auth: Vec<u8>,
}

impl Target {
    /// Reads what the browser wrote. `None` if nothing can be sent to it.
    pub fn parse(endpoint: &str, p256dh: &str, auth: &str) -> Option<Self> {
        let url = Url::parse(endpoint)
            .ok()
            .filter(|_| endpoint.len() <= MAX_ENDPOINT)?;
        let is_plain = url.username().is_empty() && url.password().is_none();
        let target = Self {
            endpoint: url,
            p256dh: BASE64.decode(p256dh).ok()?,
            auth: BASE64.decode(auth).ok().filter(|auth| auth.len() == 16)?,
        };
        // The key can be one that is not on the curve.
        let is_usable = is_plain && is_secure(&target.endpoint) && target.encrypt(b"").is_ok();
        is_usable.then_some(target)
    }

    /// The body of the request, in the encoding `aes128gcm`.
    pub fn encrypt(&self, message: &[u8]) -> anyhow::Result<Vec<u8>> {
        let mut salt = [0; 16];
        rand::fill(&mut salt)?;
        let body = self.encrypt_with(message, &PrivateKey::generate(&ECDH_P256)?, salt)?;
        ensure!(body.len() <= MAX_BODY, "the message is too long");
        Ok(body)
    }

    /// `own` and `salt` are for this message only.
    fn encrypt_with(
        &self,
        message: &[u8],
        own: &PrivateKey,
        salt: [u8; 16],
    ) -> Result<Vec<u8>, Unspecified> {
        let own_public = own.compute_public_key()?;
        let own_public = own_public.as_ref();
        let theirs = UnparsedPublicKey::new(&ECDH_P256, &self.p256dh);
        let secret = agree(own, theirs, Unspecified, |secret| {
            let secret = Salt::new(HKDF_SHA256, &self.auth).extract(secret);
            let info = [b"WebPush: info\0", self.p256dh.as_slice(), own_public];
            derive::<32>(&secret, &info)
        })?;
        let secret = Salt::new(HKDF_SHA256, &salt).extract(&secret);
        let key: [u8; 16] = derive(&secret, &[b"Content-Encoding: aes128gcm\0"])?;
        let nonce: [u8; 12] = derive(&secret, &[b"Content-Encoding: nonce\0"])?;

        // The 2 says that this is the last record. There is only one.
        let mut record = [message, &[2]].concat();
        let key = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &key)?);
        let nonce = Nonce::assume_unique_for_key(nonce);
        key.seal_in_place_append_tag(nonce, Aad::empty(), &mut record)?;
        let record_size = (MAX_BODY as u32).to_be_bytes();
        let key_length = [own_public.len() as u8];
        Ok([&salt[..], &record_size, &key_length, own_public, &record].concat())
    }
}

struct Length(usize);

impl KeyType for Length {
    fn len(&self) -> usize {
        self.0
    }
}

fn derive<const N: usize>(secret: &Prk, info: &[&[u8]]) -> Result<[u8; N], Unspecified> {
    let mut key = [0; N];
    secret.expand(info, Length(N))?.fill(&mut key)?;
    Ok(key)
}

/// The key that the browsers know this Piggy by. Without it, somebody who finds out the address of a browser could send
/// messages there.
pub struct Identity(EcdsaKeyPair);

impl Identity {
    /// A new one, as it is stored.
    pub fn generate() -> anyhow::Result<Vec<u8>> {
        let key = EcdsaKeyPair::generate(&ECDSA_P256_SHA256_FIXED_SIGNING)?;
        Ok(key.to_pkcs8v1()?.as_ref().to_vec())
    }

    pub fn read(pkcs8: &[u8]) -> anyhow::Result<Self> {
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8)?;
        Ok(Self(key))
    }

    /// The way browsers want it.
    pub fn public_key(&self) -> String {
        BASE64.encode(self.0.public_key())
    }

    /// The header `Authorization` for a push service. `origin` is where this Piggy is, for the people who run the service.
    pub fn sign(&self, endpoint: &Url, origin: &str, now: i64) -> anyhow::Result<String> {
        // Only an address with https is allowed here. Nobody can open one on localhost anyway.
        let contact = match origin.strip_prefix("http://") {
            Some(host) => format!("https://{host}"),
            None => origin.to_owned(),
        };
        let claims = json!({
            "aud": endpoint.origin().ascii_serialization(),
            "exp": now + SIGNATURE_LIFETIME,
            "sub": contact,
        });
        let parts = [json!({ "typ": "JWT", "alg": "ES256" }), claims];
        let token = parts.map(|part| BASE64.encode(part.to_string())).join(".");
        let signature = self.0.sign(&SystemRandom::new(), token.as_bytes())?;
        let signature = BASE64.encode(signature);
        let key = self.public_key();
        Ok(format!("vapid t={token}.{signature}, k={key}"))
    }
}

#[cfg(test)]
mod tests {
    use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};
    use serde_json::Value;

    use super::*;

    const KEY: &str =
        "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
    const AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";

    fn target() -> Target {
        Target::parse("https://push.example.net/push/1", KEY, AUTH).unwrap()
    }

    #[test]
    fn the_example_of_the_rfc_comes_out() {
        // RFC 8291, section 5 and appendix A.
        let own = BASE64.decode("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw");
        let own = PrivateKey::from_private_key(&ECDH_P256, &own.unwrap()).unwrap();
        let salt = BASE64.decode("DGv6ra1nlYgDCS1FRnbzlw").unwrap();
        let message = b"When I grow up, I want to be a watermelon";
        let body = target().encrypt_with(message, &own, salt.try_into().unwrap());
        let expected = "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27ml\
                        mlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPT\
                        pK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN";
        assert_eq!(BASE64.encode(body.unwrap()), expected);
    }

    #[test]
    fn every_message_gets_a_key_of_its_own() {
        let [one, other] = [(), ()].map(|()| target().encrypt(b"Hello").unwrap());
        assert_ne!(one[..16], other[..16]);
        assert_ne!(one[21..86], other[21..86]);
    }

    #[test]
    fn a_message_has_to_fit_into_one_request() {
        // Besides the message, there are a header of 86 bytes, the mark of its end, and 16 bytes that protect it.
        assert_eq!(target().encrypt(&[0; 3_993]).unwrap().len(), 4_096);
        assert!(target().encrypt(&[0; 3_994]).is_err());
    }

    #[test]
    fn only_a_safe_address_and_a_real_key_are_taken() {
        let is_taken =
            |endpoint: &str, key: &str, auth: &str| Target::parse(endpoint, key, auth).is_some();
        let url = "https://push.example.net/1";
        assert!(is_taken(url, KEY, AUTH));
        assert!(is_taken("http://127.0.0.1:4801/1", KEY, AUTH));
        for endpoint in [
            "http://push.example.net/1",
            "https://user@push.example.net/1",
            "https://user:secret@push.example.net/1",
            "file:///etc/passwd",
            "push.example.net",
            &format!("{url}{}", "a".repeat(MAX_ENDPOINT)),
        ] {
            assert!(!is_taken(endpoint, KEY, AUTH), "{endpoint}");
        }
        for (key, auth) in [
            ("", AUTH),
            (&KEY[..40], AUTH),
            // No point of the curve.
            (&KEY.replace("iw4", "iw8"), AUTH),
            (KEY, ""),
            (KEY, &AUTH[..8]),
            (KEY, "%"),
        ] {
            assert!(!is_taken(url, key, auth), "{key} {auth}");
        }
    }

    #[test]
    fn a_signature_is_for_one_push_service_and_half_a_day() {
        let identity = Identity::read(&Identity::generate().unwrap()).unwrap();
        let endpoint = "https://push.example.net:8443/push/1".parse().unwrap();
        for (origin, contact) in [
            ("https://piggy.example.com", "https://piggy.example.com"),
            ("http://localhost:4747", "https://localhost:4747"),
        ] {
            let header = identity.sign(&endpoint, origin, 1_000).unwrap();
            let (token, key) = header
                .strip_prefix("vapid t=")
                .and_then(|rest| rest.split_once(", k="))
                .unwrap();
            assert_eq!(key, identity.public_key());
            let (signed, signature) = token.rsplit_once('.').unwrap();
            let key = UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, BASE64.decode(key).unwrap());
            let signature = BASE64.decode(signature).unwrap();
            key.verify(signed.as_bytes(), &signature).unwrap();
            let parts = signed.split('.').map(|part| BASE64.decode(part).unwrap());
            let parts: Vec<Value> = parts
                .map(|part| serde_json::from_slice(&part).unwrap())
                .collect();
            let claims =
                json!({ "aud": "https://push.example.net:8443", "exp": 44_200, "sub": contact });
            assert_eq!(parts, [json!({ "typ": "JWT", "alg": "ES256" }), claims]);
        }
    }
}
