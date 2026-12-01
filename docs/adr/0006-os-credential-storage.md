# ADR 0006: Lưu khoá bí mật trong kho khoá của hệ điều hành

- **Trạng thái:** Đề xuất (Proposed)
- **Ngày:** 2026-12-01

## Bối cảnh

API key của dịch vụ AI nằm dạng chữ thường trong `app_settings.json`. Chỉ macOS có kho khoá (`auth.rs` gọi `security`); trên Windows, các hàm kho khoá luôn báo lỗi. Ngoài ra, cấu hình AI nhập trong Cài đặt không được dùng ở đâu, vì mọi chỗ gọi đều truyền chuỗi rỗng. Nút "Kiểm tra kết nối" cũng không gọi mạng.

Sắp tới app cần thêm khoá: khoá truy cập IDrive e2 và khoá chủ của bản sao lưu mã hoá. Vì vậy cần một chỗ lưu chung cho mọi khoá bí mật.

## Quyết định

1. **Module `src/secrets.rs`** có trait `SecretStore` (`get` / `set` / `delete`). Giá trị đọc ra là `Zeroizing<String>`. Mỗi khoá được đặt tên bằng `SecretRef { service, account }`.

   | Nền tảng | Kho khoá |
   | :--- | :--- |
   | Windows | Credential Manager (`CredReadW` / `CredWriteW` / `CredDeleteW`), loại generic, `CRED_PERSIST_LOCAL_MACHINE` (không đồng bộ qua máy khác) |
   | macOS | Keychain qua `security add-generic-password -U` |
   | Linux | Secret Service qua `secret-tool` |
   | Test | `MemoryStore` |

   Khoá rỗng hoặc dài quá 2560 byte (giới hạn của Credential Manager) bị từ chối.
2. **API key AI** dùng `SecretRef` `i-alo/llm-api-key`.
   - Thứ tự tìm key: biến môi trường → kho khoá → `app_settings.json`.
   - Lúc mở app, nếu `app_settings.json` còn key, worker chép key đó sang kho khoá. Chỉ khi lưu thành công, giao diện mới xoá trường trong JSON.
   - Ô key trong Cài đặt trở thành ô chỉ ghi: gõ key mới → **Lưu key** / **Xoá key**. Màn hình chỉ hiện key đã che (`sk-a…b9c1`) và nơi lưu.
3. **Gọi AI thật.**
   - `llm::chat` dùng chung một client.
   - Lỗi trả về dạng `LlmError`: Network / RateLimit / Auth / BadRequest / Server / InvalidResponse. Nội dung lỗi không bao giờ chép phần thân phản hồi.
   - `resolve_endpoint_strict` chỉ lấy endpoint từ Cài đặt hoặc biến môi trường, không tự chuyển sang opencode.json hay Ollama.
   - "Kiểm tra kết nối" gửi một yêu cầu rất nhỏ qua worker, rồi báo host, model và độ trễ.
4. **Cài sẵn "DeepSeek qua gói OpenCode Go":**
   - Base URL `https://opencode.ai/inference/go/openai/v1`, model `deepseek-v4.1-flash`.
   - Theo `GET /inference/go/v1/models` ngày 2026-12-01: không lưu dữ liệu (`zdr: true`), không dùng để huấn luyện (`training: false`).
   - Mọi yêu cầu gửi User-Agent `i-alo/<phiên bản>`. Có thêm header `x-opencode-session` khi người gọi truyền vào, theo yêu cầu của OpenCode Go.
5. **Cơ sở dữ liệu tin nhắn:**
   - Từ chối mở file có `user_version` lớn hơn `CURRENT_SCHEMA_VERSION` (theo chuẩn migration).
   - Mỗi bước nâng cấp chạy trong một transaction `IMMEDIATE`, và tăng `user_version` ngay trong transaction đó.

## Hệ quả

- **Tích cực:**
  - Key không còn nằm trong `app_settings.json`, nên không lộ khi chép, đồng bộ hay gửi file cấu hình cho người khác.
  - Có sẵn chỗ lưu khoá cho e2 và khoá sao lưu.
  - Cấu hình AI trong Cài đặt có tác dụng thật.
- **Tiêu cực / giới hạn:**
  - Credential Manager không chống được mã độc chạy dưới cùng tài khoản Windows.
  - Bản sao cũ của `app_settings.json` (và thư mục `profiles/`) vẫn còn key dạng chữ thường, nên đổi key sau khi chuyển.
  - Trên macOS, key đi qua tham số dòng lệnh của `security`.
  - Trên Linux cần cài `secret-tool`. Nếu thiếu, key ở lại `app_settings.json` và Cài đặt hiện lỗi.
  - Gói miễn phí `deepseek-v4.1-flash-free` của OpenCode chỉ dùng được bên trong OpenCode, nên i-alo dùng bản trả phí trong gói Go.

## Phương án đã cân nhắc

| Phương án | Lý do không chọn |
| :--- | :--- |
| Crate `keyring` | Thêm nhiều phụ thuộc cho ba nền tảng, trong khi `windows-sys` đã có sẵn và chỉ cần bật thêm một feature. |
| Mã hoá `app_settings.json` bằng DPAPI | Vẫn phải tự quản lý tệp; Credential Manager đã làm việc đó. |
| Gọi `opencode run` để dùng model miễn phí | `opencode run` là một agent có thể chạy lệnh; nội dung chat không tin cậy có thể điều khiển nó (prompt injection). |
