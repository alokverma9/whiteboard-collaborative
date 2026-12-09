//! Local RS256 JWKS server and JWT minter for self-contained load tests.
//!
//! Uses a test-only RSA keypair so `inkroom-server` exercises real RS256 JWT
//! verification without any auth bypass (`D-011`).

use std::net::SocketAddr;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Context;
use axum::{Json, Router, routing::get};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

pub const TEST_ISSUER: &str = "https://mock-clerk.inkroom.test";
pub const TEST_AZP: &str = "http://localhost:5173";
const KEY_1_ID: &str = "loadtest-key-1";

const KEY_1_N: &str = "nUJhlsXPoIflvYvHjhCfAMFoM5EH1pQV7_eSzCZWqIsj8750ojg00WNrMGUPVBo0CJFjQhnxJzjAG4QvfF4IFrTuCkFGf-nZ4COMxICYtn4vyA0tQJ9nRFhR5E5wi-dGnwMsx75srNX-9KDO6sNEXZVv4gECF01xryfBZUhBUN9wor4qMB6q7xAq-ngzeG8cxocAe2clkfsmxvhcnYv8NKnnYj2N1A-51OC4Tm6osiqYji8Ho8SUQtS46VH8rVDStBIAjXgjkkNUtGYmQPUWY5cb7Wxbdh-0t6732T8bSnUXJ-QudkfhnVkzO9q5u2qFmGgJUkLfXVT_S6yEZ0KiUQ";
const KEY_1_PKCS1_HEX: &str = "308204a102010002820101009d426196c5cfa087e5bd8bc78e109f00c168339107d69415eff792cc2656a88b23f3be74a23834d1636b30650f541a340891634219f12738c01b842f7c5e0816b4ee0a41467fe9d9e0238cc48098b67e2fc80d2d409f67445851e44e708be7469f032cc7be6cacd5fef4a0ceeac3445d956fe20102174d71af27c165484150df70a2be2a301eaaef102afa7833786f1cc687007b672591fb26c6f85c9d8bfc34a9e7623d8dd40fb9d4e0b84e6ea8b22a988e2f07a3c49442d4b8e951fcad50d2b412008d7823924354b4662640f51663971bed6c5b761fb4b7aef7d93f1b4a751727e42e7647e19d59333bdab9bb6a859868095242df5d54ff4bac846742a25102030100010281ff1177348889c50e39e71c482e0c549ee1bb3089344ba04d6c9b49eadc7940dc20d6a16baf4aee65a6fa064f61c65b3c16f872c7c03466859a743d42a016f51d0678c97157f8b989f23284fdd24f49b914edd30025449a7a6ef109cc9dac0c6e7f219b67a6b870f0afeec0f4433107ddf3da0a02dd9d9462d35066ff7ae0a1a8d542d2cca1c07ede4009660ccfd9f25e358533d868d960f018b4e4903a04910e807cf8672bbe10eecef93f975619ebdd4209e2c39560b3239ee5634333853fe99b64d97442955fbdf79fedfd8573b04450b1b3575e15bd5e75f83090760e14fe53a7a1e1aeb83ebc1920fe9bcad7bff25f4ca46d3109e1aec47c16c1ceaf66a102818100ced6cd2b389c3a53f916e41086a92607d74ceb5e365dd6b3d609fccc33e8fa272f39417858b45d63e43705a6d8f2bab8b803f468a97be15b06b7b77a914e54178f3c2c7713f1cca802b8d79cc10c8bd6bddea0168b9b922537ebe0f07e368bc1325cfd032f85165920df554d1f96120db164e67ab295369834419f14befdab3902818100c2a2e17b04fd18142149bf385f252ecb842ae145f8507585f8c0be8055460edd82ed5fdfcd4ecda8b58315ff3e8ebf5eeb92d355ba6f819d595f993ac31d94d82ec35d7b77f53f33443f097fa5fc350994c576ee0f215d596e16fdd3646a658152a17354be3a9bcd9b330739a0040fa97c81e3ecc5bfb72a4b644e8953cd77d90281803762c36bb86bf51e794bcce433fae5492238e1a9c7ab170beedb9bcade779b4c94d3a31963bf6066983cb791b6f44055a848bed0abd9953db7adc83ed4dc019e91674e8cd0556634f30da606be96ea77253e90e5989a9ee6c273b23713c4ed655d641308205865e495edd7bca021a251f2578f73f990051f7a96bbcf65592dd902818100ab7968814331df66ccb4f61ca9e64e45ca992482ca73c83651a32db24e6e3c667714be24a3f24b49d93035cefbc4336162d5a60e9f03e203485bead95450d973642f864a62b2d40d4c90e4c36aeeb9a3494876b0e0ef9a1851df3b9c639940f8205e510755d8b8aef98e894d0166d28d953db21a4555d3ff1510b80850a6727102818064642e881258297d2631d412457fde506755ff0b8a557a909725a556b8544f8821c562ecfc484d7c9903551f9884aae2ca4f7051750584875fdcc4b27f633bb19759b426f9d7b3b396fb16e5e66e09922ae522e9532ac60d5fd2bc14c0b409eb7bd15aae8d42b2fa20c96f24d0789a7256ded1bbc4cb04e396bd11e2ef2cfbfb";

#[derive(Debug, Serialize)]
struct TestClaims {
    sub: String,
    iss: String,
    azp: String,
    exp: i64,
    nbf: i64,
    name: String,
}

/// Running local JWKS HTTP server handle.
pub struct LocalJwksServer {
    addr: SocketAddr,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl LocalJwksServer {
    /// Start a local HTTP server serving `/.well-known/jwks.json`.
    pub async fn start() -> anyhow::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .context("bind local JWKS server")?;
        let addr = listener.local_addr().context("JWKS local_addr")?;
        let (tx, rx) = oneshot::channel();

        let app = Router::new().route("/.well-known/jwks.json", get(jwks_handler));
        tokio::spawn(async move {
            let server = axum::serve(listener, app).with_graceful_shutdown(async {
                let _ = rx.await;
            });
            let _ = server.await;
        });

        Ok(Self {
            addr,
            shutdown_tx: Some(tx),
        })
    }

    /// Return the full JWKS endpoint URL.
    pub fn jwks_url(&self) -> String {
        format!("http://{}/.well-known/jwks.json", self.addr)
    }
}

impl Drop for LocalJwksServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

async fn jwks_handler() -> Json<Value> {
    Json(json!({
        "keys": [{
            "kty": "RSA",
            "use": "sig",
            "alg": "RS256",
            "kid": KEY_1_ID,
            "n": KEY_1_N,
            "e": "AQAB"
        }]
    }))
}

/// Mint a valid RS256 JWT for `sub` with a 4-hour expiry.
pub fn mint_jwt(sub: &str, name: &str) -> anyhow::Result<String> {
    let der = decode_hex(KEY_1_PKCS1_HEX)?;
    let key = EncodingKey::from_rsa_der(&der);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("system clock before UNIX_EPOCH")?
        .as_secs()
        .cast_signed();

    let claims = TestClaims {
        sub: sub.to_owned(),
        iss: TEST_ISSUER.to_owned(),
        azp: TEST_AZP.to_owned(),
        exp: now + 14_400,
        nbf: now - 30,
        name: name.to_owned(),
    };

    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some(KEY_1_ID.to_owned());
    encode(&header, &claims, &key).context("sign RS256 JWT")
}

fn decode_hex(hex: &str) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(hex.len().is_multiple_of(2), "odd hex length");
    let mut out = Vec::with_capacity(hex.len() / 2);
    let (chunks, _) = hex.as_bytes().as_chunks::<2>();
    for chunk in chunks {
        let s = std::str::from_utf8(chunk).context("invalid utf-8 hex")?;
        let byte = u8::from_str_radix(s, 16).context("invalid hex digit")?;
        out.push(byte);
    }
    Ok(out)
}
