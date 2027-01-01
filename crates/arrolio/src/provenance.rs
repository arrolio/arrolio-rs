//! C2PA-style provenance manifests: deterministic canonical JSON, SHA-256
//! content hashing, manifest id and detached signature verification.
//!
//! Signing is performed by OpenSSL (`openssl dgst -sha256 -verify`) when the
//! CLI is available; manifests without a signature remain readable but are
//! reported as invalid credentials.

use std::process::Command;

use serde_json::{json, Map, Value};

/// Filename of the embedded provenance manifest.
pub const MANIFEST_FILENAME: &str = "arrolio-provenance.json";

#[derive(Debug, Clone, Default)]
pub struct ProvenanceConfig {
    pub issuer: String,
    pub timestamp: String,
    pub actions: Vec<Value>,
    pub assertions: Vec<Value>,
    pub claims: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VerificationResult {
    pub signed: bool,
    pub signature_valid: bool,
    pub manifest_id_valid: bool,
    pub issuer: String,
    pub timestamp: String,
    pub errors: Vec<String>,
}

impl VerificationResult {
    pub fn valid(&self) -> bool {
        self.signed && self.signature_valid && self.manifest_id_valid && self.errors.is_empty()
    }
}

/// Pure-Rust SHA-256 (FIPS 180-4).
#[allow(unknown_lints)]
#[allow(clippy::chunks_exact_to_as_chunks)]
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (bytes.len() as u64) * 8;
    let mut padded = bytes.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (index, word) in chunk.chunks_exact(4).enumerate() {
            w[index] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for index in 16..64 {
            let s0 = w[index - 15].rotate_right(7)
                ^ w[index - 15].rotate_right(18)
                ^ (w[index - 15] >> 3);
            let s1 = w[index - 2].rotate_right(17)
                ^ w[index - 2].rotate_right(19)
                ^ (w[index - 2] >> 10);
            w[index] = w[index - 16]
                .wrapping_add(s0)
                .wrapping_add(w[index - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for index in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[index])
                .wrapping_add(w[index]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = [0u8; 32];
    for (index, word) in h.iter().enumerate() {
        out[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    sha256(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn canonical(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let pairs: Vec<String> = keys
                .into_iter()
                .map(|key| format!("{}:{}", Value::String(key.clone()), canonical(&map[key])))
                .collect();
            format!("{{{}}}", pairs.join(","))
        }
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(canonical).collect::<Vec<_>>().join(",")
        ),
        other => other.to_string(),
    }
}

/// Canonical compact JSON used for manifest ids and signatures.
pub fn canonical_json(value: &Value) -> String {
    canonical(value)
}

/// Builds an unsigned manifest payload and sets its deterministic manifest id.
///
/// Mirrors the Ruby reference layout: `c2pa.actions`, `c2pa.hash.data` and
/// (when non-empty) `arrolio.ingredients` assertions are synthesized before
/// caller-supplied assertions.
pub fn build_manifest(config: &ProvenanceConfig, asset_hash: &str, ingredients: Value) -> Value {
    let actions: Vec<Value> = config
        .actions
        .iter()
        .map(|action| {
            let mut action = action.clone();
            if action.get("action").is_some() && action.get("when").is_none() {
                action["when"] = Value::String(config.timestamp.clone());
            }
            action
        })
        .collect();
    let mut assertions = vec![
        json!({"label": "c2pa.actions", "data": {"actions": actions}}),
        json!({"label": "c2pa.hash.data", "data": {"alg": "sha256", "hash": asset_hash}}),
    ];
    let ingredients_empty = ingredients.as_object().is_none_or(|map| map.is_empty());
    if !ingredients_empty {
        assertions.push(json!({"label": "arrolio.ingredients", "data": ingredients}));
    }
    assertions.extend(config.assertions.iter().cloned());
    let mut payload = json!({
        "claim_generator": format!("arrolio-rs/{}", env!("CARGO_PKG_VERSION")),
        "issuer": config.issuer,
        "timestamp": config.timestamp,
        "actions": actions,
        "assertions": assertions,
        "ingredients": ingredients,
        "claims": Value::Object(config.claims.clone()),
        "asset_hash": { "alg": "sha256", "hash": asset_hash },
    });
    let manifest_id = sha256_hex(canonical(&payload).as_bytes());
    payload["manifest_id"] = Value::String(manifest_id);
    payload
}

/// Extracts the embedded provenance manifest JSON from PDF bytes.
pub fn extract_manifest(pdf: &[u8]) -> Result<Value, String> {
    let text = String::from_utf8_lossy(pdf);
    let mut search = text.as_ref();
    while let Some(start) = search.find("stream") {
        let after = &search[start + 6..];
        let body_start = after
            .strip_prefix("\r\n")
            .or_else(|| after.strip_prefix('\n'))
            .ok_or_else(|| "malformed PDF stream".to_string())?;
        let Some(end) = body_start.find("endstream") else {
            break;
        };
        let body = body_start[..end].trim_end_matches(['\r', '\n']);
        if body.contains("\"claim_generator\"") {
            let from = body
                .find('{')
                .ok_or_else(|| "malformed provenance manifest".to_string())?;
            let to = body
                .rfind('}')
                .ok_or_else(|| "malformed provenance manifest".to_string())?;
            if let Ok(manifest) = serde_json::from_str::<Value>(&body[from..=to]) {
                return Ok(manifest);
            }
            return Err("malformed provenance manifest".to_string());
        }
        search = &body_start[end + 9..];
    }
    if text.contains(MANIFEST_FILENAME) {
        Err("malformed provenance manifest in PDF".to_string())
    } else {
        Err("no provenance manifest found in PDF".to_string())
    }
}

/// Verifies a manifest's `manifest_id` and (when OpenSSL is available) its
/// detached signature using the embedded X.509 certificate.
pub fn verify_manifest(manifest: &Value) -> VerificationResult {
    let signature = manifest.get("signature");
    let signed = signature.is_some_and(|value| value.is_object());
    let mut payload = manifest.clone();
    if let Some(object) = payload.as_object_mut() {
        object.remove("signature");
    }
    let mut errors = Vec::new();
    if !signed {
        errors.push("manifest is unsigned".to_string());
    }
    let signature_valid = if signed {
        verify_signature(&canonical(&payload), signature.unwrap())
    } else {
        false
    };
    if signed && !signature_valid {
        errors.push("manifest signature is invalid".to_string());
    }
    let mut unsigned = payload.clone();
    if let Some(object) = unsigned.as_object_mut() {
        object.remove("manifest_id");
    }
    let manifest_id_valid = manifest
        .get("manifest_id")
        .and_then(Value::as_str)
        .is_some_and(|id| sha256_hex(canonical(&unsigned).as_bytes()) == id);
    if !manifest_id_valid {
        errors.push("manifest_id does not match payload".to_string());
    }
    VerificationResult {
        signed,
        signature_valid,
        manifest_id_valid,
        issuer: manifest
            .get("issuer")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        timestamp: manifest
            .get("timestamp")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        errors,
    }
}

fn verify_signature(payload: &str, signature: &Value) -> bool {
    let Some(certificate) = signature.get("certificate").and_then(Value::as_str) else {
        return false;
    };
    let alg = signature
        .get("alg")
        .and_then(Value::as_str)
        .unwrap_or("RS256");
    let Some(signature) = signature.get("signature").and_then(Value::as_str) else {
        return false;
    };
    let (Some(cert_der), Some(sig_der)) = (decode_base64(certificate), decode_base64(signature))
    else {
        return false;
    };
    let directory = std::env::temp_dir().join(format!("arrolio-prov-{}", std::process::id()));
    if std::fs::create_dir_all(&directory).is_err() {
        return false;
    }
    let cert_path = directory.join("cert.der");
    let sig_path = directory.join("sig.der");
    let payload_path = directory.join("payload.bin");
    let pub_path = directory.join("pub.pem");
    if std::fs::write(&cert_path, &cert_der).is_err()
        || std::fs::write(&sig_path, &sig_der).is_err()
        || std::fs::write(&payload_path, payload.as_bytes()).is_err()
    {
        return false;
    }
    let output = Command::new("openssl")
        .args(["x509", "-inform", "DER", "-pubkey", "-noout", "-in"])
        .arg(&cert_path)
        .output();
    let Ok(output) = output else { return false };
    if !output.status.success() || std::fs::write(&pub_path, &output.stdout).is_err() {
        return false;
    }
    let verify = if alg == "EdDSA" {
        Command::new("openssl")
            .args(["pkeyutl", "-verify", "-rawin", "-pubin", "-inkey"])
            .arg(&pub_path)
            .arg("-sigfile")
            .arg(&sig_path)
            .arg("-in")
            .arg(&payload_path)
            .output()
    } else {
        Command::new("openssl")
            .args(["dgst", "-sha256", "-verify"])
            .arg(&pub_path)
            .arg("-signature")
            .arg(&sig_path)
            .arg(&payload_path)
            .output()
    };
    let _ = std::fs::remove_dir_all(&directory);
    verify.is_ok_and(|result| result.status.success())
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut output = Vec::new();
    let mut buffer: u32 = 0;
    let mut bits = 0u32;
    for byte in input.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' => continue,
            _ => return None,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(output)
}
