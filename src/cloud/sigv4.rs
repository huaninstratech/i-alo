//! AWS Signature Version 4 for S3-compatible storage (IDrive e2), as pure functions.
//!
//! Verified against the signed examples in the AWS S3 SigV4 documentation and the RFC 4231
//! HMAC-SHA256 vectors (`tests/cloud_sigv4_vectors.rs`).

use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// Access key pair; the secret is zeroized on drop and never printed.
#[derive(Clone)]
pub struct Credentials {
    pub access_key_id: String,
    pub secret_access_key: Zeroizing<String>,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("access_key_id", &self.access_key_id)
            .field("secret_access_key", &"<redacted>")
            .finish()
    }
}

/// SHA-256 of an empty body.
pub const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
/// Payload hash for presigned URLs.
pub const UNSIGNED_PAYLOAD: &str = "UNSIGNED-PAYLOAD";

const BLOCK: usize = 64;

/// HMAC-SHA256 (RFC 2104) over `sha2`.
pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut k = Zeroizing::new([0u8; BLOCK]);
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.iter().map(|b| b ^ 0x36).collect::<Vec<u8>>());
    inner.update(data);
    let inner_hash = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(k.iter().map(|b| b ^ 0x5c).collect::<Vec<u8>>());
    outer.update(inner_hash);
    outer.finalize().into()
}

/// Lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Hex SHA-256 of `data`.
pub fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

/// RFC 3986 percent-encoding as S3 expects: unreserved characters stay, everything else is
/// `%XX` (uppercase); `/` stays only when `keep_slash`.
pub fn uri_encode(input: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        let unreserved = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
        if unreserved || (keep_slash && b == b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `key=value&…` sorted by encoded key, both sides encoded.
pub fn canonical_query(params: &[(String, String)]) -> String {
    let mut encoded: Vec<(String, String)> = params
        .iter()
        .map(|(k, v)| (uri_encode(k, false), uri_encode(v, false)))
        .collect();
    encoded.sort();
    encoded
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

/// The request parts SigV4 covers.
#[derive(Debug, Clone)]
pub struct RequestToSign<'a> {
    pub method: &'a str,
    /// Unencoded path, e.g. `/bucket/accounts/1/media/ab.jpg`.
    pub path: &'a str,
    /// Unencoded query parameters.
    pub query: &'a [(String, String)],
    /// Every header to sign, including `host`, `x-amz-date` and `x-amz-content-sha256`.
    pub headers: &'a [(String, String)],
    pub payload_sha256: &'a str,
}

fn signed_and_canonical_headers(headers: &[(String, String)]) -> (String, String) {
    let mut h: Vec<(String, String)> = headers
        .iter()
        .map(|(k, v)| {
            (
                k.trim().to_ascii_lowercase(),
                v.split_whitespace().collect::<Vec<_>>().join(" "),
            )
        })
        .collect();
    h.sort();
    let canonical: String = h.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
    let signed = h
        .iter()
        .map(|(k, _)| k.as_str())
        .collect::<Vec<_>>()
        .join(";");
    (signed, canonical)
}

/// SigV4 canonical request (step 1 of the AWS algorithm).
pub fn canonical_request(req: &RequestToSign<'_>) -> String {
    let (signed, canonical_headers) = signed_and_canonical_headers(req.headers);
    format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        req.method,
        uri_encode(req.path, true),
        canonical_query(req.query),
        canonical_headers,
        signed,
        req.payload_sha256
    )
}

fn scope(amz_date: &str, region: &str) -> String {
    format!(
        "{}/{region}/s3/aws4_request",
        &amz_date[..8.min(amz_date.len())]
    )
}

fn signature(canonical: &str, amz_date: &str, region: &str, creds: &Credentials) -> String {
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{}\n{}",
        scope(amz_date, region),
        sha256_hex(canonical.as_bytes())
    );
    let secret = Zeroizing::new(format!("AWS4{}", creds.secret_access_key.as_str()));
    let k_date = hmac_sha256(
        secret.as_bytes(),
        &amz_date.as_bytes()[..8.min(amz_date.len())],
    );
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"s3");
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    hex(&hmac_sha256(&k_signing, string_to_sign.as_bytes()))
}

/// `Authorization` header value for a request whose headers already include `host`,
/// `x-amz-date` (= `amz_date`) and `x-amz-content-sha256`.
pub fn authorization(
    req: &RequestToSign<'_>,
    amz_date: &str,
    region: &str,
    creds: &Credentials,
) -> String {
    let (signed, _) = signed_and_canonical_headers(req.headers);
    let sig = signature(&canonical_request(req), amz_date, region, creds);
    format!(
        "AWS4-HMAC-SHA256 Credential={}/{},SignedHeaders={signed},Signature={sig}",
        creds.access_key_id,
        scope(amz_date, region)
    )
}

/// Query string (without `?`) of a presigned GET valid for `expires_secs`.
pub fn presigned_query(
    host: &str,
    path: &str,
    amz_date: &str,
    expires_secs: u64,
    region: &str,
    creds: &Credentials,
) -> String {
    let query = vec![
        (
            "X-Amz-Algorithm".to_string(),
            "AWS4-HMAC-SHA256".to_string(),
        ),
        (
            "X-Amz-Credential".to_string(),
            format!("{}/{}", creds.access_key_id, scope(amz_date, region)),
        ),
        ("X-Amz-Date".to_string(), amz_date.to_string()),
        ("X-Amz-Expires".to_string(), expires_secs.to_string()),
        ("X-Amz-SignedHeaders".to_string(), "host".to_string()),
    ];
    let headers = [("host".to_string(), host.to_string())];
    let canonical = canonical_request(&RequestToSign {
        method: "GET",
        path,
        query: &query,
        headers: &headers,
        payload_sha256: UNSIGNED_PAYLOAD,
    });
    let sig = signature(&canonical, amz_date, region, creds);
    format!("{}&X-Amz-Signature={sig}", canonical_query(&query))
}

/// `YYYYMMDDTHHMMSSZ` for a Unix time in seconds.
pub fn amz_date(unix_secs: i64) -> String {
    chrono::DateTime::from_timestamp(unix_secs, 0)
        .map(|d| d.format("%Y%m%dT%H%M%SZ").to_string())
        .unwrap_or_default()
}
