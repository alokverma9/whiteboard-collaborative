//! Test-only RSA keypairs, mock JWKS server (`wiremock`), and Clerk JWT minter (`P03-05`).
//!
//! Never compiled into production binaries; contains zero auth bypasses (`D-011`).

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::cast_sign_loss
)]

use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use inkroom_server::{
    auth::{JwksClient, JwksConfig, JwtValidator},
    config::Config,
    http::{AppState, build_router_with_state},
};
use inkroom_store::PgPool;
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use serde::Serialize;
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

pub const TEST_ISSUER: &str = "https://mock-clerk.inkroom.test";
pub const TEST_AZP: &str = "http://localhost:5173";
pub const KEY_1_ID: &str = "test-key-1";
pub const KEY_2_ID: &str = "test-key-2";

const KEY_1_N: &str = "nUJhlsXPoIflvYvHjhCfAMFoM5EH1pQV7_eSzCZWqIsj8750ojg00WNrMGUPVBo0CJFjQhnxJzjAG4QvfF4IFrTuCkFGf-nZ4COMxICYtn4vyA0tQJ9nRFhR5E5wi-dGnwMsx75srNX-9KDO6sNEXZVv4gECF01xryfBZUhBUN9wor4qMB6q7xAq-ngzeG8cxocAe2clkfsmxvhcnYv8NKnnYj2N1A-51OC4Tm6osiqYji8Ho8SUQtS46VH8rVDStBIAjXgjkkNUtGYmQPUWY5cb7Wxbdh-0t6732T8bSnUXJ-QudkfhnVkzO9q5u2qFmGgJUkLfXVT_S6yEZ0KiUQ";
const KEY_1_PKCS1_HEX: &str = "308204a102010002820101009d426196c5cfa087e5bd8bc78e109f00c168339107d69415eff792cc2656a88b23f3be74a23834d1636b30650f541a340891634219f12738c01b842f7c5e0816b4ee0a41467fe9d9e0238cc48098b67e2fc80d2d409f67445851e44e708be7469f032cc7be6cacd5fef4a0ceeac3445d956fe20102174d71af27c165484150df70a2be2a301eaaef102afa7833786f1cc687007b672591fb26c6f85c9d8bfc34a9e7623d8dd40fb9d4e0b84e6ea8b22a988e2f07a3c49442d4b8e951fcad50d2b412008d7823924354b4662640f51663971bed6c5b761fb4b7aef7d93f1b4a751727e42e7647e19d59333bdab9bb6a859868095242df5d54ff4bac846742a25102030100010281ff1177348889c50e39e71c482e0c549ee1bb3089344ba04d6c9b49eadc7940dc20d6a16baf4aee65a6fa064f61c65b3c16f872c7c03466859a743d42a016f51d0678c97157f8b989f23284fdd24f49b914edd30025449a7a6ef109cc9dac0c6e7f219b67a6b870f0afeec0f4433107ddf3da0a02dd9d9462d35066ff7ae0a1a8d542d2cca1c07ede4009660ccfd9f25e358533d868d960f018b4e4903a04910e807cf8672bbe10eecef93f975619ebdd4209e2c39560b3239ee5634333853fe99b64d97442955fbdf79fedfd8573b04450b1b3575e15bd5e75f83090760e14fe53a7a1e1aeb83ebc1920fe9bcad7bff25f4ca46d3109e1aec47c16c1ceaf66a102818100ced6cd2b389c3a53f916e41086a92607d74ceb5e365dd6b3d609fccc33e8fa272f39417858b45d63e43705a6d8f2bab8b803f468a97be15b06b7b77a914e54178f3c2c7713f1cca802b8d79cc10c8bd6bddea0168b9b922537ebe0f07e368bc1325cfd032f85165920df554d1f96120db164e67ab295369834419f14befdab3902818100c2a2e17b04fd18142149bf385f252ecb842ae145f8507585f8c0be8055460edd82ed5fdfcd4ecda8b58315ff3e8ebf5eeb92d355ba6f819d595f993ac31d94d82ec35d7b77f53f33443f097fa5fc350994c576ee0f215d596e16fdd3646a658152a17354be3a9bcd9b330739a0040fa97c81e3ecc5bfb72a4b644e8953cd77d90281803762c36bb86bf51e794bcce433fae5492238e1a9c7ab170beedb9bcade779b4c94d3a31963bf6066983cb791b6f44055a848bed0abd9953db7adc83ed4dc019e91674e8cd0556634f30da606be96ea77253e90e5989a9ee6c273b23713c4ed655d641308205865e495edd7bca021a251f2578f73f990051f7a96bbcf65592dd902818100ab7968814331df66ccb4f61ca9e64e45ca992482ca73c83651a32db24e6e3c667714be24a3f24b49d93035cefbc4336162d5a60e9f03e203485bead95450d973642f864a62b2d40d4c90e4c36aeeb9a3494876b0e0ef9a1851df3b9c639940f8205e510755d8b8aef98e894d0166d28d953db21a4555d3ff1510b80850a6727102818064642e881258297d2631d412457fde506755ff0b8a557a909725a556b8544f8821c562ecfc484d7c9903551f9884aae2ca4f7051750584875fdcc4b27f633bb19759b426f9d7b3b396fb16e5e66e09922ae522e9532ac60d5fd2bc14c0b409eb7bd15aae8d42b2fa20c96f24d0789a7256ded1bbc4cb04e396bd11e2ef2cfbfb";

const KEY_2_N: &str = "pkbklmBChMXP5rdsShZurCkXR5mf2_kongLvNb30sldYOp26mtNhyNq9ZUHZKNA1bLVYmtQHpoTiEhA7z8sMvnNCS1yfVEPT4naEoQgat3yLFdhjFxX6es8O6lzoqoo0Bbo8xIeLiP5h58Uy-B5BNG_c6xX9t4bF1qyRF0G3Jrk_FPtKsLZWx9nABKdKHYzMT4WMwypHZf1um6D_bwEcKhgzrG4MlgCNOZfeRhNpGLnGp45CjL_B-M7zFODopHDopTBfPr-UdosNlGHX72BaJZFPtaINrd7R4xgfB_gdYoK2thB2zrpUmdZd40BkVpjNnYwpFIOwegB3skWBbwkQrQ";
const KEY_2_PKCS1_HEX: &str = "308204a20201000282010100a646e496604284c5cfe6b76c4a166eac291747999fdbf9289e02ef35bdf4b257583a9dba9ad361c8dabd6541d928d0356cb5589ad407a684e212103bcfcb0cbe73424b5c9f5443d3e27684a1081ab77c8b15d8631715fa7acf0eea5ce8aa8a3405ba3cc4878b88fe61e7c532f81e41346fdceb15fdb786c5d6ac911741b726b93f14fb4ab0b656c7d9c004a74a1d8ccc4f858cc32a4765fd6e9ba0ff6f011c2a1833ac6e0c96008d3997de46136918b9c6a78e428cbfc1f8cef314e0e8a470e8a5305f3ebf94768b0d9461d7ef605a25914fb5a20dadded1e3181f07f81d6282b6b61076ceba5499d65de340645698cd9d8c291483b07a0077b245816f0910ad02030100010282010007e2833af5481a3b362362edcdea97e76e9065cb0d67553e9d959689d61ee92916ac3ae80b28fc71559c1715e30a1a2b7a62f4176d780a67b13fb988d88ef0a5045aafafadf7853ae2398c0b05d31c81d9a798ca04217cedff6d1de4777d04ce383a4f60e36b94bcb9604ffbdd83b3c45c8c9d923ea48a0dce23034356d0ac53976030ad417614c6a2e6c5f57e2eb8962cef4b43c2c241a1b2db6030ec47ddd9d3fcdb60b6a82fa6f115b08cabd82985b75891685b8fe4d1079a1ff17a1a892f01e19ea91f2fa0fa6e08957b33cb4b5567dea5506367e0b22654a2f22e982fcae24b27e16e86d27c098a8cf44159519131ee9577bc2e49c10760a04d888364e902818100dea2919884845a08134207f96f4cd6a138cb717baa073f57bf117338596d908f65c50840efcb8d255ce4c843b9a1801abbc754646f161042e1920f4dcc1ae17061c7163209d24656327053f484e31ab59d0df735077b6edde569ac6f072c4c3b2c4d03c9527e40ae70aa5e2169d014301190cc1e02cf322b4707debdaf2480b902818100bf3222bc111b800411e9e3886ca45f306bb83752c8ccfac40aae662e03887480b352b4ef0508b35bf07ff61efc12522e28a6ca3c45ccc12ecc5ac73568085f8b738739a02c60c98acadee6435c1d7a07cb8f3904692b3de339bac7f3dbe29e75a9d5414447a35aab9dd5168c88591864ff23ac5889a6a7e04cc36325ca66cd9502818025644a6dc23bf45f0cd4f73fe6789247aba147a30c70812bfc9432b4d1183cc248c669d7762ecabaeeba220475e5f0fd0c72b2f2d7516e53bd4ce9b318479f7b5f80af72a201a5fc8e261d83a0d9ffbf66ec548b9c8117a2bf081b84de408b6118d4aa812290bfce4c6fe0b55def2ba4d31e6d99d0c0f9dd18e5f27c0b31674902818012a21d367ce8543291585cff67af2143c3cbc14085274ced1c2960f5ed0c38666e9389e49d75fa9ce434645522b5da627b3dbe09dfb793c02ed44e03cb6ebd7906ba5008672acb998629f100f19241d94ea257a93162b0765ba2f367b5af414830540337574ff93f2e739cedf73fcf9bd02db6d72e1b1ad34647e87abf5e037d02818023553c1e309b757e6100632a70113de87d8676e033ca61dc6e2c551d148f1877e74cde879d52c8b2516af7f7a296794770c1d7cf54653d6760d973fbc922b88612011962d3e0148d33105a06f5f09b3dc400f717530183fb6eddb32e324229c6bc7ebd595c2dcfb22bdc0e0d01f0e9c366afedbe05e95ab8892f997636578d8f";

fn decode_hex(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

pub fn base64url_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3f) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3f) as usize] as char);
        }
    }
    out
}

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        .cast_signed()
}

pub fn jwk_json(kid: &str) -> serde_json::Value {
    let n = match kid {
        KEY_1_ID => KEY_1_N,
        KEY_2_ID => KEY_2_N,
        other => panic!("unknown test key id: {other}"),
    };
    json!({
        "kty": "RSA",
        "use": "sig",
        "alg": "RS256",
        "kid": kid,
        "n": n,
        "e": "AQAB"
    })
}

pub fn key_1_modulus_str() -> &'static str {
    KEY_1_N
}

fn encoding_key_for(kid: &str) -> EncodingKey {
    let hex = match kid {
        KEY_1_ID => KEY_1_PKCS1_HEX,
        KEY_2_ID => KEY_2_PKCS1_HEX,
        other => panic!("unknown test key id: {other}"),
    };
    EncodingKey::from_rsa_der(&decode_hex(hex))
}

#[derive(Debug, Clone, Serialize)]
pub struct TestJwtClaims {
    pub sub: String,
    pub iss: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub azp: Option<String>,
    pub exp: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nbf: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "avatarUrl")]
    pub avatar_url: Option<String>,
}

impl TestJwtClaims {
    pub fn valid(sub: &str) -> Self {
        let now = now_unix();
        Self {
            sub: sub.to_owned(),
            iss: TEST_ISSUER.to_owned(),
            azp: Some(TEST_AZP.to_owned()),
            exp: now + 300,
            nbf: Some(now - 5),
            name: Some("Ada Lovelace".to_owned()),
            avatar_url: Some("https://img.inkroom.test/ada.png".to_owned()),
        }
    }
}

pub fn mint_rs256_token(kid: Option<&str>, claims: &TestJwtClaims) -> String {
    let mut header = Header::new(Algorithm::RS256);
    header.kid = kid.map(ToOwned::to_owned);
    let key_id = kid.unwrap_or(KEY_1_ID);
    let signing_key = match key_id {
        KEY_1_ID | KEY_2_ID => encoding_key_for(key_id),
        // Sign with key 1 when testing an unknown `kid` in the header.
        _ => encoding_key_for(KEY_1_ID),
    };
    encode(&header, claims, &signing_key).unwrap()
}

pub fn mint_alg_none_token(claims: &TestJwtClaims) -> String {
    let header_b64 = base64url_encode(br#"{"alg":"none","typ":"JWT"}"#);
    let payload_bytes = serde_json::to_vec(claims).unwrap();
    let payload_b64 = base64url_encode(&payload_bytes);
    format!("{header_b64}.{payload_b64}.")
}

pub fn mint_hs256_with_public_key(claims: &TestJwtClaims) -> String {
    let mut header = Header::new(Algorithm::HS256);
    header.kid = Some(KEY_1_ID.to_owned());
    encode(
        &header,
        claims,
        &EncodingKey::from_secret(KEY_1_N.as_bytes()),
    )
    .unwrap()
}

pub struct TestAuthHarness {
    pub jwks_server: MockServer,
    pub config: Config,
    pub jwks_client: JwksClient,
}

impl TestAuthHarness {
    pub async fn start() -> Self {
        let jwks_server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/.well-known/jwks.json"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({ "keys": [jwk_json(KEY_1_ID)] })),
            )
            .mount(&jwks_server)
            .await;

        let jwks_url = format!("{}/.well-known/jwks.json", jwks_server.uri());
        let env = HashMap::from([
            (
                "DATABASE_URL",
                "postgres://inkroom:supersecretpassword@127.0.0.1:5432/inkroom",
            ),
            ("HTTP_BIND", "127.0.0.1:0"),
            ("METRICS_BIND", "127.0.0.1:0"),
            ("ALLOWED_ORIGINS", "http://localhost:5173"),
            ("CLERK_ISSUER", TEST_ISSUER),
            ("CLERK_JWKS_URL", jwks_url.as_str()),
            ("CLERK_AUTHORIZED_PARTIES", TEST_AZP),
        ]);
        let config = Config::from_env_with(|k| env.get(k).map(|v| (*v).to_owned())).unwrap();

        let mut jwks_cfg = JwksConfig::new(&jwks_url);
        jwks_cfg.refetch_cooldown = Duration::from_millis(60);
        jwks_cfg.request_timeout = Duration::from_millis(120);
        let jwks_client = JwksClient::new(jwks_cfg).unwrap();

        Self {
            jwks_server,
            config,
            jwks_client,
        }
    }

    pub fn validator(&self) -> JwtValidator {
        JwtValidator::new(
            self.jwks_client.clone(),
            TEST_ISSUER,
            vec![TEST_AZP.to_owned()],
        )
    }

    pub fn router_with_pool(&self, pool: PgPool) -> axum::Router {
        let state = AppState::with_pool(pool, self.config.db_pool.health_check_timeout)
            .with_auth(self.validator());
        build_router_with_state(&self.config, state)
    }

    pub fn router_with_pool_and_redeem_quota(
        &self,
        pool: PgPool,
        quota: governor::Quota,
    ) -> axum::Router {
        let state = AppState::with_pool(pool, self.config.db_pool.health_check_timeout)
            .with_auth(self.validator())
            .with_redeem_quota(quota);
        build_router_with_state(&self.config, state)
    }
}
