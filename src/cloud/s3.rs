//! Minimal S3 client for IDrive e2: signed PUT/GET/HEAD/DELETE/list and presigned GET.
//!
//! Uses its own `reqwest` client without the Zalo cookie jar or headers. Never logs
//! `Authorization` headers, signatures or presigned URLs.

use std::sync::atomic::{AtomicI64, Ordering};

use super::sigv4::{self, Credentials, RequestToSign, EMPTY_SHA256};

/// Why an S3 call failed; decides between retrying and pausing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum S3Error {
    Network {
        timeout: bool,
    },
    /// Wrong or revoked key (`InvalidAccessKeyId`, `SignatureDoesNotMatch`, `AccessDenied`).
    Auth(String),
    /// Wrong bucket or region; `region_hint` comes from the error body when present.
    Config {
        code: String,
        region_hint: Option<String>,
    },
    ClockSkew,
    NotFound,
    TooLarge,
    /// 5xx or `SlowDown`.
    Busy(u16),
    Other(u16, String),
}

impl S3Error {
    /// Failures worth retrying later.
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Network { .. } | Self::Busy(_) | Self::ClockSkew)
    }
}

impl std::fmt::Display for S3Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Network { timeout: true } => write!(f, "e2 không phản hồi kịp"),
            Self::Network { timeout: false } => write!(f, "Không kết nối được tới e2"),
            Self::Auth(code) => write!(f, "e2 từ chối khoá truy cập ({code})"),
            Self::Config {
                code,
                region_hint: Some(r),
            } => write!(
                f,
                "Sai cấu hình bucket/region ({code}); e2 gợi ý region «{r}»"
            ),
            Self::Config {
                code,
                region_hint: None,
            } => write!(f, "Sai cấu hình bucket/region ({code})"),
            Self::ClockSkew => write!(f, "Đồng hồ máy lệch quá nhiều so với e2"),
            Self::NotFound => write!(f, "Không tìm thấy đối tượng trên e2"),
            Self::TooLarge => write!(f, "Tệp quá lớn cho e2"),
            Self::Busy(code) => write!(f, "e2 đang bận (HTTP {code})"),
            Self::Other(code, c) => write!(f, "e2 trả lỗi HTTP {code} {c}"),
        }
    }
}

impl std::error::Error for S3Error {}

/// Text of the first `<tag>…</tag>` in an S3 XML body, with basic entities decoded.
pub fn xml_tag(body: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = body.find(&open)? + open.len();
    let end = body[start..].find(&close)? + start;
    Some(
        body[start..end]
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&"),
    )
}

/// Map an HTTP status and S3 error body to an [`S3Error`].
pub fn classify(status: u16, body: &str) -> S3Error {
    let code = xml_tag(body, "Code").unwrap_or_default();
    match code.as_str() {
        "InvalidAccessKeyId" | "SignatureDoesNotMatch" | "AccessDenied" | "InvalidToken" => {
            S3Error::Auth(code)
        }
        "NoSuchBucket"
        | "AuthorizationHeaderMalformed"
        | "PermanentRedirect"
        | "IllegalLocationConstraintException" => S3Error::Config {
            code,
            region_hint: xml_tag(body, "Region"),
        },
        "RequestTimeTooSkewed" => S3Error::ClockSkew,
        "NoSuchKey" => S3Error::NotFound,
        "EntityTooLarge" => S3Error::TooLarge,
        "SlowDown" => S3Error::Busy(status),
        _ => match status {
            401 | 403 => S3Error::Auth(if code.is_empty() {
                status.to_string()
            } else {
                code
            }),
            404 => S3Error::NotFound,
            413 => S3Error::TooLarge,
            500..=599 => S3Error::Busy(status),
            _ => S3Error::Other(status, code),
        },
    }
}

/// One listed object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectInfo {
    pub key: String,
    pub size: u64,
    pub last_modified: String,
}

/// Parse a ListObjectsV2 response body.
pub fn parse_list(body: &str) -> Vec<ObjectInfo> {
    body.split("<Contents>")
        .skip(1)
        .filter_map(|chunk| {
            let item = chunk.split("</Contents>").next()?;
            Some(ObjectInfo {
                key: xml_tag(item, "Key")?,
                size: xml_tag(item, "Size")?.trim().parse().ok()?,
                last_modified: xml_tag(item, "LastModified").unwrap_or_default(),
            })
        })
        .collect()
}

/// Client for one bucket.
pub struct S3Client {
    scheme: String,
    host: String,
    region: String,
    bucket: String,
    path_style: bool,
    creds: Credentials,
    http: reqwest::Client,
    clock_offset_secs: AtomicI64,
}

impl std::fmt::Debug for S3Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Client")
            .field("host", &self.host)
            .field("region", &self.region)
            .field("bucket", &self.bucket)
            .field("path_style", &self.path_style)
            .finish_non_exhaustive()
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl S3Client {
    /// Build a client for `endpoint` (`https://host[:port]`).
    ///
    /// # Errors
    /// Returns an error when the endpoint has no host or the HTTP client cannot be built.
    pub fn new(
        endpoint: &str,
        region: &str,
        bucket: &str,
        path_style: bool,
        creds: Credentials,
    ) -> anyhow::Result<Self> {
        let url = reqwest::Url::parse(endpoint.trim())?;
        let host = url
            .host_str()
            .ok_or_else(|| anyhow::anyhow!("Endpoint e2 thiếu tên máy chủ"))?;
        let host = match url.port() {
            Some(p) => format!("{host}:{p}"),
            None => host.to_string(),
        };
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(15))
            .user_agent(concat!("i-alo/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self {
            scheme: url.scheme().to_string(),
            host,
            region: if region.trim().is_empty() {
                "us-east-1".to_string()
            } else {
                region.trim().to_string()
            },
            bucket: bucket.trim().to_string(),
            path_style,
            creds,
            http,
            clock_offset_secs: AtomicI64::new(0),
        })
    }

    /// Host and unencoded path addressing `key` (empty key = the bucket itself).
    pub fn locate(&self, key: &str) -> (String, String) {
        let key = key.trim_start_matches('/');
        if self.path_style {
            let path = if key.is_empty() {
                format!("/{}", self.bucket)
            } else {
                format!("/{}/{key}", self.bucket)
            };
            (self.host.clone(), path)
        } else {
            (format!("{}.{}", self.bucket, self.host), format!("/{key}"))
        }
    }

    fn url(&self, host: &str, path: &str, query: &str) -> String {
        let encoded = sigv4::uri_encode(path, true);
        if query.is_empty() {
            format!("{}://{host}{encoded}", self.scheme)
        } else {
            format!("{}://{host}{encoded}?{query}", self.scheme)
        }
    }

    fn amz_date(&self) -> String {
        sigv4::amz_date(now_secs() + self.clock_offset_secs.load(Ordering::Relaxed))
    }

    async fn send(
        &self,
        method: reqwest::Method,
        key: &str,
        query: &[(String, String)],
        body: Option<(bytes::Bytes, &str)>,
        timeout: std::time::Duration,
    ) -> Result<reqwest::Response, S3Error> {
        for attempt in 0..2 {
            let (host, path) = self.locate(key);
            let date = self.amz_date();
            let payload = match &body {
                Some((data, _)) => sigv4::sha256_hex(data),
                None => EMPTY_SHA256.to_string(),
            };
            let headers = vec![
                ("host".to_string(), host.clone()),
                ("x-amz-content-sha256".to_string(), payload.clone()),
                ("x-amz-date".to_string(), date.clone()),
            ];
            let auth = sigv4::authorization(
                &RequestToSign {
                    method: method.as_str(),
                    path: &path,
                    query,
                    headers: &headers,
                    payload_sha256: &payload,
                },
                &date,
                &self.region,
                &self.creds,
            );
            let url = self.url(&host, &path, &sigv4::canonical_query(query));
            let mut req = self
                .http
                .request(method.clone(), url)
                .timeout(timeout)
                .header("x-amz-content-sha256", payload)
                .header("x-amz-date", date)
                .header(reqwest::header::AUTHORIZATION, auth);
            if let Some((data, content_type)) = &body {
                req = req
                    .header(reqwest::header::CONTENT_TYPE, *content_type)
                    .body(data.clone());
            }
            let resp = req.send().await.map_err(|e| S3Error::Network {
                timeout: e.is_timeout(),
            })?;
            if resp.status().is_success() {
                return Ok(resp);
            }
            let status = resp.status().as_u16();
            let server_date = resp
                .headers()
                .get(reqwest::header::DATE)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| chrono::DateTime::parse_from_rfc2822(v).ok())
                .map(|d| d.timestamp());
            let text = if method == reqwest::Method::HEAD {
                String::new()
            } else {
                resp.text().await.unwrap_or_default()
            };
            let err = classify(status, &text);
            if err == S3Error::ClockSkew && attempt == 0 {
                if let Some(server) = server_date {
                    self.clock_offset_secs
                        .store(server - now_secs(), Ordering::Relaxed);
                    continue;
                }
            }
            return Err(err);
        }
        Err(S3Error::ClockSkew)
    }

    /// Check that the bucket exists and the key may access it.
    ///
    /// # Errors
    /// Returns the classified [`S3Error`].
    pub async fn head_bucket(&self) -> Result<(), S3Error> {
        self.send(
            reqwest::Method::HEAD,
            "",
            &[],
            None,
            std::time::Duration::from_secs(20),
        )
        .await
        .map(|_| ())
    }

    /// Upload `data` to `key`, signing its SHA-256.
    ///
    /// # Errors
    /// Returns the classified [`S3Error`].
    pub async fn put_object(
        &self,
        key: &str,
        data: bytes::Bytes,
        content_type: &str,
    ) -> Result<(), S3Error> {
        let secs = 60 + data.len() as u64 / 50_000;
        self.send(
            reqwest::Method::PUT,
            key,
            &[],
            Some((data, content_type)),
            std::time::Duration::from_secs(secs),
        )
        .await
        .map(|_| ())
    }

    /// Download `key`.
    ///
    /// # Errors
    /// Returns [`S3Error::NotFound`] for a missing key, otherwise the classified error.
    pub async fn get_object(&self, key: &str) -> Result<bytes::Bytes, S3Error> {
        let resp = self
            .send(
                reqwest::Method::GET,
                key,
                &[],
                None,
                std::time::Duration::from_secs(300),
            )
            .await?;
        resp.bytes().await.map_err(|e| S3Error::Network {
            timeout: e.is_timeout(),
        })
    }

    /// Size of `key`, or `None` when it does not exist.
    ///
    /// # Errors
    /// Returns the classified [`S3Error`] for failures other than "not found".
    pub async fn head_object(&self, key: &str) -> Result<Option<u64>, S3Error> {
        match self
            .send(
                reqwest::Method::HEAD,
                key,
                &[],
                None,
                std::time::Duration::from_secs(20),
            )
            .await
        {
            Ok(resp) => Ok(Some(resp.content_length().unwrap_or(0))),
            Err(S3Error::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Delete `key`; deleting a missing key succeeds.
    ///
    /// # Errors
    /// Returns the classified [`S3Error`].
    pub async fn delete_object(&self, key: &str) -> Result<(), S3Error> {
        match self
            .send(
                reqwest::Method::DELETE,
                key,
                &[],
                None,
                std::time::Duration::from_secs(20),
            )
            .await
        {
            Ok(_) | Err(S3Error::NotFound) => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// List up to `max_keys` objects under `prefix` (one ListObjectsV2 page).
    ///
    /// # Errors
    /// Returns the classified [`S3Error`].
    pub async fn list_objects(
        &self,
        prefix: &str,
        max_keys: u32,
    ) -> Result<Vec<ObjectInfo>, S3Error> {
        let query = vec![
            ("list-type".to_string(), "2".to_string()),
            ("max-keys".to_string(), max_keys.to_string()),
            ("prefix".to_string(), prefix.to_string()),
        ];
        let resp = self
            .send(
                reqwest::Method::GET,
                "",
                &query,
                None,
                std::time::Duration::from_secs(30),
            )
            .await?;
        let body = resp.text().await.map_err(|e| S3Error::Network {
            timeout: e.is_timeout(),
        })?;
        Ok(parse_list(&body))
    }

    /// Presigned GET URL for `key`, valid `ttl_secs` (at most 15 minutes).
    pub fn presign_get(&self, key: &str, ttl_secs: u64) -> String {
        let (host, path) = self.locate(key);
        let query = sigv4::presigned_query(
            &host,
            &path,
            &self.amz_date(),
            ttl_secs.min(900),
            &self.region,
            &self.creds,
        );
        self.url(&host, &path, &query)
    }

    /// HTTP status of an unsigned GET of `key`; a private bucket answers 401/403.
    ///
    /// # Errors
    /// Returns [`S3Error::Network`] when the request cannot be sent.
    pub async fn anonymous_get_status(&self, key: &str) -> Result<u16, S3Error> {
        let (host, path) = self.locate(key);
        let resp = self
            .http
            .get(self.url(&host, &path, ""))
            .timeout(std::time::Duration::from_secs(20))
            .send()
            .await
            .map_err(|e| S3Error::Network {
                timeout: e.is_timeout(),
            })?;
        Ok(resp.status().as_u16())
    }
}
