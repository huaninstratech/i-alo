//! IDrive e2 (S3-compatible) storage: SigV4 signing, a minimal client, settings, and the
//! connection probe (ADR 0008).

pub mod backup;
pub mod config;
pub mod mirror;
pub mod s3;
pub mod sigv4;

use s3::{S3Client, S3Error};

/// One step of the connection probe and its outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeStep {
    pub label: &'static str,
    pub result: Result<(), String>,
}

fn random_hex() -> String {
    let mut buf = [0u8; 8];
    if getrandom::fill(&mut buf).is_err() {
        return format!("{}", std::process::id());
    }
    sigv4::hex(&buf)
}

/// Check the bucket end to end: reach it, write, read back, prove anonymous reads are
/// refused, then delete the probe object. Stops at the first failing step.
pub async fn probe(client: &S3Client, uin: &str) -> Vec<ProbeStep> {
    let mut steps = Vec::new();
    let key = format!(
        "accounts/{}/.probe/{}",
        if uin.is_empty() { "_" } else { uin },
        random_hex()
    );
    let body = bytes::Bytes::from(format!("i-alo probe {key}"));
    let fail = |e: S3Error| Err(e.to_string());

    let reach = client.head_bucket().await.or_else(fail);
    let ok = reach.is_ok();
    steps.push(ProbeStep {
        label: "Kết nối tới bucket",
        result: reach,
    });
    if !ok {
        return steps;
    }
    let put = client
        .put_object(&key, body.clone(), "text/plain")
        .await
        .or_else(fail);
    let ok = put.is_ok();
    steps.push(ProbeStep {
        label: "Ghi tệp thử",
        result: put,
    });
    if !ok {
        return steps;
    }
    let read = match client.get_object(&key).await {
        Ok(data) if data == body => Ok(()),
        Ok(_) => Err("Nội dung đọc về không khớp".to_string()),
        Err(e) => Err(e.to_string()),
    };
    steps.push(ProbeStep {
        label: "Đọc lại tệp thử",
        result: read,
    });
    let private = match client.anonymous_get_status(&key).await {
        Ok(401 | 403) => Ok(()),
        Ok(code) => Err(format!(
            "Người ngoài đọc được tệp (HTTP {code}); hãy đặt bucket ở chế độ riêng tư"
        )),
        Err(e) => Err(e.to_string()),
    };
    steps.push(ProbeStep {
        label: "Bucket riêng tư",
        result: private,
    });
    steps.push(ProbeStep {
        label: "Xoá tệp thử",
        result: client.delete_object(&key).await.or_else(fail),
    });
    steps
}
