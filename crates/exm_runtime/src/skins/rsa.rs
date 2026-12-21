//! Локальний RSA-2048 підпис `SHA1withRSA` та Yggdrasil/MC 26.x метадані для `LocalSkinServer`.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use num_bigint::BigUint;
use sha1::Sha1;
use sha2::Digest;

/// Валідний DER/PEM RSA-2048 SubjectPublicKeyInfo для `authlib-injector` і `YggdrasilMinecraftSessionService`
/// (відповідає локальному ключу `YGGDRASIL_RSA_N_HEX` / `YGGDRASIL_RSA_D_HEX` для реального `SHA1withRSA` підпису).
const YGGDRASIL_PUBLIC_KEY_PEM: &str = "-----BEGIN PUBLIC KEY-----\n\
MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEApG7rxPlxoK4DqbPtWQB7\n\
eGcmzu9/UKRnc6vhzKYjpPhhgpTfNJZ5HwsZp7uS8qo4Zc2W2kvb2+Sv9ig1EuQf\n\
zimx07GLjegvwAE+zXIiniKdz3xb0jFalU8MeeDspMJIY1Gfjc4pg6n20jYTRm1G\n\
hZT3ch062RMno862Ac5N4xuS5UAs44E/ZZKQHvIy7lJ9FR+adW0h+x734GxaS61W\n\
AVHIenJNFUEbCqEScUhPE4fhxDVMedrHmEOwNcRPs2sG+IO4e3y9w33ifKfGM8Wv\n\
l6iQdcTbTh253VzVpo63Z+xc5vgNTSLDRcj0aauMl5w0qe6nouDdaXc3L8FSFsez\n\
yQIDAQAB\n\
-----END PUBLIC KEY-----\n";

pub(super) const YGGDRASIL_RSA_N_HEX: &str = "a46eebc4f971a0ae03a9b3ed59007b786726ceef7f50a46773abe1cca623a4f8618294df3496791f0b19a7bb92f2aa3865cd96da4bdbdbe4aff6283512e41fce29b1d3b18b8de82fc0013ecd72229e229dcf7c5bd2315a954f0c79e0eca4c24863519f8dce2983a9f6d23613466d468594f7721d3ad91327a3ceb601ce4de31b92e5402ce3813f6592901ef232ee527d151f9a756d21fb1ef7e06c5a4bad560151c87a724d15411b0aa11271484f1387e1c4354c79dac79843b035c44fb36b06f883b87b7cbdc37de27ca7c633c5af97a89075c4db4e1db9dd5cd5a68eb767ec5ce6f80d4d22c345c8f469ab8c979c34a9eea7a2e0dd6977372fc15216c7b3c9";

const YGGDRASIL_RSA_D_HEX: &str = "9b3527ce513573d94d13ce05e6d091bae082bd294b1f2f4f86db62d2ecaf10747275f3578c27cc4405123e44cb3bca78597f6938bc09d6d151562435949347822dd0f064d1b92cc48593a757fcb7b8542c694094db1e42c6544b0e6fc46ef003abdbcba2ea4a3d411cfce695e3101a54d47b8c7712a8fb6f9b2aee995dc61eead08859df6dd3589d185fb10f8a3550ada7d93d1da2eec2ae0f848ca532b9eb29303071ca4353513de231988390cd6a8341700bc9a6843a6e276e21697652fdb1292f84030ea2aaa51b2fc2ccb1250499586fd53e391362efb5ec9ff05eb07d819385a073adc8b9cb44fdb294f79dc85657a22ca2a1012b6f8493a8d29b620a5";

/// Обчислює криптографічно валідний `SHA1withRSA` (RSASSA-PKCS1-v1_5) підпис для Yggdrasil `properties[0].signature`,
/// який приймає `YggdrasilMinecraftSessionService` у Minecraft 1.7..1.21..26.4.
pub(super) fn yggdrasil_rsa_sha1_sign(data: &[u8]) -> String {
    const SHA1_DER_PREFIX: [u8; 15] = [
        0x30, 0x21, 0x30, 0x09, 0x06, 0x05, 0x2b, 0x0e, 0x03, 0x02, 0x1a, 0x05, 0x00, 0x04, 0x14,
    ];
    let digest = Sha1::digest(data);
    let mut em = Vec::with_capacity(256);
    em.push(0x00);
    em.push(0x01);
    em.resize(256 - 1 - SHA1_DER_PREFIX.len() - digest.len(), 0xFF);
    em.push(0x00);
    em.extend_from_slice(&SHA1_DER_PREFIX);
    em.extend_from_slice(&digest);

    let m = BigUint::from_bytes_be(&em);
    let n = BigUint::parse_bytes(YGGDRASIL_RSA_N_HEX.as_bytes(), 16).expect("valid RSA N");
    let d = BigUint::parse_bytes(YGGDRASIL_RSA_D_HEX.as_bytes(), 16).expect("valid RSA D");
    let sig_bytes = m.modpow(&d, &n).to_bytes_be();
    let mut padded = vec![0u8; 256usize.saturating_sub(sig_bytes.len())];
    padded.extend_from_slice(&sig_bytes);
    B64.encode(padded)
}

fn yggdrasil_public_key_der_b64() -> String {
    YGGDRASIL_PUBLIC_KEY_PEM
        .lines()
        .filter(|l| !l.starts_with("-----"))
        .collect::<Vec<_>>()
        .join("")
}

pub(super) fn yggdrasil_publickeys_json() -> String {
    let pk = yggdrasil_public_key_der_b64();
    serde_json::json!({
        "profilePropertyKeys": [{ "publicKey": pk }],
        "playerCertificateKeys": [{ "publicKey": pk }]
    })
    .to_string()
}

/// Відповідь для нового `MinecraftServicesDiscoveryService` у Minecraft 26.x (`authlib 13+`),
/// яку `authlib-injector` перенаправляє на `/https/discovery.minecraftservices.com/minecraft/client`.
pub(super) fn mc26_discovery_json(port: u16) -> String {
    let base = format!("http://127.0.0.1:{port}");
    serde_json::json!({
        "authentication": {
            "endpoints": {
                "getPublicKeys": {
                    "uri": format!("{base}/publickeys")
                }
            }
        },
        "session": {
            "endpoints": {
                "getProfileById": {
                    "uri": format!("{base}/sessionserver/session/minecraft/profile/")
                },
                "verify": {
                    "uri": format!("{base}/sessionserver/session/minecraft/hasJoined")
                },
                "join": {
                    "uri": format!("{base}/sessionserver/session/minecraft/join")
                }
            }
        },
        "player": {
            "endpoints": {
                "getAttributes": {
                    "uri": format!("{base}/player/attributes")
                },
                "getBlocklist": {
                    "uri": format!("{base}/blocklist")
                }
            }
        },
        "profiles": {
            "endpoints": {
                "getManyByName": {
                    "uri": format!("{base}/api/profiles/minecraft")
                },
                "getByName": {
                    "uri": format!("{base}/api/users/profiles/minecraft/")
                },
                "getTexture": {
                    "validUris": [
                        format!("{base}/"),
                        "https://textures.minecraft.net/",
                        "https://textures.mojang.com/",
                        "http://skinsystem.ely.by/",
                        "https://skinsystem.ely.by/"
                    ]
                }
            }
        },
        "telemetry": {
            "endpoints": {
                "sendEvents": {
                    "uri": format!("{base}/telemetry/events")
                }
            }
        }
    })
    .to_string()
}

pub(super) fn yggdrasil_root_metadata_json() -> String {
    serde_json::json!({
        "meta": {
            "serverName": "EXMLauncher Skin Server",
            "implementationName": "exmlauncher-skin-proxy",
            "implementationVersion": exm_core::CORE_VERSION,
            "feature.non_email_login": true
        },
        "skinDomains": [
            "127.0.0.1",
            "localhost",
            ".minecraft.net",
            ".mojang.com",
            ".ely.by",
            "textures.minecraft.net",
            "skinsystem.ely.by"
        ],
        "signaturePublickey": YGGDRASIL_PUBLIC_KEY_PEM
    })
    .to_string()
}
