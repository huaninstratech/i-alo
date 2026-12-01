# ADR 0008: Chép media và sao lưu mã hoá lên IDrive e2

- **Trạng thái:** Đề xuất (Proposed)
- **Ngày:** 2026-12-01
- **Liên quan:** [ADR 0006](0006-os-credential-storage.md) (kho khoá), [ADR 0004](0004-gateway-remote-mode.md) (máy đại diện)

## Bối cảnh

Ảnh, ghi âm, tệp và video trong tin nhắn đang trỏ thẳng vào CDN của Zalo. Link CDN hết hạn; khi đó máy chủ trả về một ảnh 1–2 px, và ảnh giả này bị lưu vào cache vĩnh viễn ("Ảnh đã hết hạn trên Zalo"). Bản gốc chỉ được giữ khi người dùng tự mở hoặc lưu. Người dùng muốn bỏ phụ thuộc vào kho tệp của Zalo, chép mọi loại tệp sang **IDrive e2** (tương thích S3, bucket riêng tư), và sao lưu cả nội dung tin nhắn.

## Quyết định

1. **Tự viết client S3 nhỏ** (`src/cloud/`), thay vì dùng `aws-sdk-s3`, `rust-s3` hay `object_store`. Các bộ đó nặng hoặc kéo theo native-tls.
   - **Ký SigV4** bằng hàm thuần, kèm HMAC-SHA256 tự viết trên crate `sha2` có sẵn (RFC 2104). Đã kiểm bằng test vector RFC 4231 và 5 ví dụ ký chính thức của AWS (GET, PUT, lifecycle, list, presign).
   - **Địa chỉ:** mặc định path-style, có tuỳ chọn virtual-hosted. Region mặc định `us-east-1`.
   - **Thao tác:** PUT (ký đúng SHA-256 của nội dung), GET, HEAD, HEAD bucket, ListObjectsV2, DELETE, URL ký sẵn (presign) tối đa 15 phút.
   - **Lỗi được gom nhóm:**

     | Nhóm | Mã lỗi | Xử lý |
     | :--- | :--- | :--- |
     | Mạng / máy chủ bận | lỗi mạng, 5xx, `SlowDown` | thử lại sau |
     | Sai khoá | `InvalidAccessKeyId`, `SignatureDoesNotMatch`, `AccessDenied` | tạm dừng |
     | Sai cấu hình | `NoSuchBucket`, `AuthorizationHeaderMalformed`… | tạm dừng, gợi ý region đúng từ thân lỗi |
     | Lệch giờ | `RequestTimeTooSkewed` | lấy giờ từ header `Date` của máy chủ, thử lại một lần |

   - **Bảo mật:** dùng client riêng, không gửi cookie hay header của Zalo. Không ghi log `Authorization`, chữ ký hay URL đã ký. `Debug` của khoá luôn che phần bí mật.
2. **Endpoint** phải qua `endpoints::validate_e2_endpoint`: chỉ `https`, cổng 443, không có tài khoản trong URL, không có đường dẫn. Host phải là `*.idrivee2.com` hoặc `*.idrivee2-<số>.com`. Đây là ngoại lệ có kiểm soát cho quy tắc "mọi host nằm trong `endpoints.rs`": host do người dùng nhập, nhưng luật kiểm tra nằm trong `endpoints.rs`.
3. **Cấu hình:**
   - `cloud_config.json` trong thư mục dữ liệu (ghi nguyên tử, quyền riêng): endpoint, region, bucket, access key id, path-style, các công tắc chép media và sao lưu.
   - Secret key chỉ nằm trong kho khoá hệ điều hành (`i-alo/e2-secret-access-key`).
   - Tab Cài đặt **Lưu trữ đám mây** có ô secret chỉ ghi.
   - Nút **Kiểm tra kết nối** chạy 5 bước:
     1. HEAD bucket.
     2. Ghi một tệp thử.
     3. Đọc lại và so sánh.
     4. GET không ký phải bị từ chối (401/403), chứng minh bucket riêng tư.
     5. Xoá tệp thử.
4. **Chép media** (PR sau):
   - Bảng phụ `media_objects` / `media_blobs`, đưa vào hàng đợi bằng trigger SQL để bắt mọi đường ghi tin. Không sửa `raw_json`, vì `upsert_message` sẽ ghi đè.
   - Khoá đối tượng theo nội dung: `accounts/<uin>/media/<sha[0..2]>/<sha256>.<ext>`.
   - Chỉ máy giữ phiên Zalo mới chép.
   - Khi đọc: thử cache trên máy, rồi link Zalo, rồi tới e2 qua URL ký có kiểm SHA-256.
5. **Sao lưu tin nhắn** (PR sau):
   - Quy trình: `VACUUM INTO`, nén zstd, mã hoá AES-256-GCM theo khúc. Khoá dữ liệu của từng bản được bọc bằng khoá chủ trong kho khoá. Lần đầu bật bắt buộc xác nhận đã cất khoá khôi phục.
   - Không bao giờ kèm `session.json`, cookie hay `cloud_config.json`.

## Hệ quả

- **Tích cực:**
  - Tệp còn xem được sau khi link Zalo hết hạn.
  - Dữ liệu nằm trong bucket riêng của người dùng.
  - Không thêm crate mạng hay crate mã hoá mới.
- **Tiêu cực:**
  - Media của người khác trong nhóm nằm trên bucket của người dùng. Media chưa mã hoá phía client, chỉ có HTTPS và bucket riêng tư. Cân nhắc Nghị định 13/2023.
  - Tốn dung lượng và băng thông e2, nhất là khi chép lại video cũ.
  - Lệch giờ quá 15 phút khiến chữ ký bị từ chối; app tự sửa một lần.
  - Mất khoá khôi phục thì mất bản sao lưu.

## Phương án đã cân nhắc

| Phương án | Lý do không chọn |
| :--- | :--- |
| `aws-sdk-s3` / `object_store` | Phụ thuộc lớn, kéo theo TLS khác. |
| Bucket công khai với link chia sẻ | Ai có link cũng xem được; người dùng chọn bucket riêng tư. |
| Ghi link e2 vào `raw_json` | `upsert_message` ghi đè `raw_json` mỗi khi Zalo gửi lại tin. |
