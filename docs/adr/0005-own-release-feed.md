# ADR 0005: Tắt kiểm tra và tải cập nhật từ GitHub gốc

- **Trạng thái:** Đề xuất (Proposed)
- **Ngày:** 2026-12-01
- **Liên quan:** [ADR 0002](0002-self-updater.md) (giữ nguyên hợp đồng tải và cài; chỉ tắt nguồn phát hành)

## Bối cảnh

Bản này được build từ một bản sao riêng của mã nguồn, có thêm các bản vá bảo mật. Bộ cập nhật theo ADR 0002 lại hỏi kho GitHub gốc `ctdoteam1110/ctdozlite`, lúc khởi động và sau đó mỗi 30 phút. Khi bên gốc phát hành bản mới hơn (v0.1.5 ngày 2026-11-30, trong khi bản này là 0.1.4), app hiện hộp thoại, gửi thông báo hệ thống và mời bấm **Cập nhật ngay**.

Bấm vào thì app tải tệp chạy do người khác build về và thay bản đang chạy, nên mất các bản vá của bản này. Tệp tải về không được ký. Nếu bản phát hành không kèm mã băm, app vẫn cho cài. Tiêu đề bản phát hành còn được đưa thẳng vào lệnh PowerShell để hiện thông báo Windows. Cài đặt `auto_check_updates` có tồn tại nhưng code không đọc tới, nên người dùng không tắt được.

## Quyết định

1. Hằng `updater::UPSTREAM_RELEASES_ENABLED = false` khoá toàn bộ đường cập nhật:
   - Không gửi lượt kiểm tra lúc mở app và không chạy vòng kiểm tra mỗi 30 phút.
   - `fetch_github_latest_release` trả lỗi ngay, không gửi request nào; lỗi này hiện ra ở giao diện, giao diện dòng lệnh và `--check-update`.
   - `apply_github_release_update` từ chối tải và cài.
2. Lý do hiện cho người dùng nằm trong `updater::UPSTREAM_RELEASES_DISABLED_REASON`, đồng thời hiện sẵn trong thẻ Cập nhật của Cài đặt.
3. Mã tải và cài của ADR 0002 giữ nguyên, để sau này có thể trỏ sang nguồn phát hành của chính bản này.

## Hệ quả

- Tích cực:
  - App không gửi request nào tới GitHub nữa.
  - Không còn đường nào thay bản đang chạy bằng tệp của người khác.
  - Lỗi đưa tiêu đề bản phát hành vào PowerShell không còn bị gọi tới.
- Tiêu cực:
  - Muốn cập nhật thì phải tự build lại.
  - Không còn thông báo khi bên gốc ra bản vá; cần tự theo dõi kho gốc và gộp thay đổi về.
- Việc tiếp theo: nếu bản này có kênh phát hành riêng (ví dụ bản phát hành trên Gitea, kèm chữ ký và mã băm bắt buộc), thêm nguồn đó rồi mới bật lại.

## Phương án đã cân nhắc

| Phương án | Lý do không chọn |
| :--- | :--- |
| Trỏ bộ cập nhật sang kho Gitea | Kho đang riêng tư, app phải mang token mới đọc được; chưa có quy trình phát hành và ký bản build. |
| Cho bật lại qua biến môi trường | Mở lại đúng đường rủi ro này chỉ bằng một cấu hình; chưa có nhu cầu. |
| Chỉ ẩn hộp thoại, vẫn kiểm tra | Vẫn gọi GitHub định kỳ và vẫn cài được khi bấm từ Cài đặt. |
