use zalo_rust::cloud::sigv4::{
    authorization, canonical_request, hex, hmac_sha256, presigned_query, sha256_hex, Credentials,
    RequestToSign, EMPTY_SHA256,
};

const DATE: &str = "20130524T000000Z";
const HOST: &str = "examplebucket.s3.amazonaws.com";

fn creds() -> Credentials {
    Credentials {
        access_key_id: "AKIAIOSFODNN7EXAMPLE".into(),
        secret_access_key: zeroize::Zeroizing::new(
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
        ),
    }
}

fn h(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn hmac_matches_rfc4231() {
    assert_eq!(
        hex(&hmac_sha256(&[0x0b; 20], b"Hi There")),
        "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
    );
    assert_eq!(
        hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
    assert_eq!(
        hex(&hmac_sha256(
            &[0xaa; 131],
            b"Test Using Larger Than Block-Size Key - Hash Key First"
        )),
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
    );
}

#[test]
fn aws_get_object_example() {
    let headers = h(&[
        ("Host", HOST),
        ("Range", "bytes=0-9"),
        ("x-amz-content-sha256", EMPTY_SHA256),
        ("x-amz-date", DATE),
    ]);
    let req = RequestToSign {
        method: "GET",
        path: "/test.txt",
        query: &[],
        headers: &headers,
        payload_sha256: EMPTY_SHA256,
    };
    assert_eq!(
        canonical_request(&req),
        format!(
            "GET\n/test.txt\n\nhost:{HOST}\nrange:bytes=0-9\nx-amz-content-sha256:{EMPTY_SHA256}\nx-amz-date:{DATE}\n\nhost;range;x-amz-content-sha256;x-amz-date\n{EMPTY_SHA256}"
        )
    );
    assert_eq!(
        authorization(&req, DATE, "us-east-1", &creds()),
        "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request,SignedHeaders=host;range;x-amz-content-sha256;x-amz-date,Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
    );
}

#[test]
fn aws_put_object_example() {
    let payload = sha256_hex(b"Welcome to Amazon S3.");
    assert_eq!(
        payload,
        "44ce7dd67c959e0d3524ffac1771dfbba87d2b6b4b4e99e42034a8b803f8b072"
    );
    let headers = h(&[
        ("Date", "Fri, 24 May 2013 00:00:00 GMT"),
        ("Host", HOST),
        ("x-amz-date", DATE),
        ("x-amz-storage-class", "REDUCED_REDUNDANCY"),
        ("x-amz-content-sha256", &payload),
    ]);
    let req = RequestToSign {
        method: "PUT",
        path: "/test$file.text",
        query: &[],
        headers: &headers,
        payload_sha256: &payload,
    };
    assert!(authorization(&req, DATE, "us-east-1", &creds())
        .ends_with("Signature=98ad721746da40c64f1a55b78f14c238d841ea1380cd77a1b5971af0ece108bd"));
}

#[test]
fn aws_bucket_lifecycle_and_list_examples() {
    let headers = h(&[
        ("Host", HOST),
        ("x-amz-content-sha256", EMPTY_SHA256),
        ("x-amz-date", DATE),
    ]);
    let lifecycle = [("lifecycle".to_string(), String::new())];
    let req = RequestToSign {
        method: "GET",
        path: "/",
        query: &lifecycle,
        headers: &headers,
        payload_sha256: EMPTY_SHA256,
    };
    assert!(authorization(&req, DATE, "us-east-1", &creds())
        .ends_with("Signature=fea454ca298b7da1c68078a5d1bdbfbbe0d65c699e0f91ac7a200a0136783543"));
    let list = [
        ("max-keys".to_string(), "2".to_string()),
        ("prefix".to_string(), "J".to_string()),
    ];
    let req = RequestToSign {
        query: &list,
        ..req
    };
    assert!(authorization(&req, DATE, "us-east-1", &creds())
        .ends_with("Signature=34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7"));
}

#[test]
fn aws_presigned_url_example() {
    let query = presigned_query(HOST, "/test.txt", DATE, 86400, "us-east-1", &creds());
    assert_eq!(
        query,
        "X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=AKIAIOSFODNN7EXAMPLE%2F20130524%2Fus-east-1%2Fs3%2Faws4_request&X-Amz-Date=20130524T000000Z&X-Amz-Expires=86400&X-Amz-SignedHeaders=host&X-Amz-Signature=aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404"
    );
}

#[test]
fn debug_output_hides_the_secret() {
    let text = format!("{:?}", creds());
    assert!(text.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(!text.contains("wJalrXUtnFEMI"));
}
