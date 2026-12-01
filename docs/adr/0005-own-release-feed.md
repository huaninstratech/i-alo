# ADR 0005: Nhận cập nhật từ repo `huaninstratech/i-alo` thay vì repo gốc

- **Trạng thái:** Đề xuất (Proposed)
- **Ngày:** 2026-12-01
- **Liên quan:** [ADR 0002](0002-self-updater.md). Hợp đồng `latest.json`, cách tải và cách cài giữ nguyên; chỉ đổi nguồn phát hành và bắt buộc có SHA-256.

## Bối cảnh

Bản này được build từ một bản sao riêng của mã nguồn, có thêm các bản vá bảo mật và chế độ máy đại diện. Bộ cập nhật theo ADR 0002 lại hỏi kho GitHub gốc `ctdoteam1110/ctdozlite`, lúc khởi động và sau đó mỗi 30 phút. Khi bên gốc ra bản mới hơn (v0.1.5 ngày 2026-11-30, trong khi bản này là 0.1.4), app mời **Cập nhật ngay**. Bấm vào thì app tải bản build của người khác về thay bản đang chạy, nên mất các bản vá. Tệp tải về không được ký, và nếu bản phát hành không kèm mã băm thì app vẫn cho cài.

Chủ bản build có repo GitHub công khai riêng là `huaninstratech/i-alo`, chứa cùng mã nguồn và cùng workflow phát hành.

## Quyết định

1. `updater::RELEASE_REPO = "huaninstratech/i-alo"` là nguồn duy nhất cho mọi việc liên quan tới cập nhật: kiểm tra lúc mở app, kiểm tra mỗi 30 phút, nút **Kiểm tra cập nhật**, giao diện dòng lệnh và `--check-update`. App không bao giờ gọi tới repo gốc.
2. **Bắt buộc SHA-256.** `updater::require_published_sha256` từ chối cài một tệp khi bản phát hành không công bố mã băm cho tệp đó, dù là trong `latest.json`, trong mô tả bản phát hành hay trong `SHA256SUMS.txt`.
3. Workflow `ci-release.yml` ghi địa chỉ repo vào `latest.json` theo `GITHUB_SERVER_URL` và `GITHUB_REPOSITORY`, không viết cứng repo gốc.
4. GitHub Actions trên `huaninstratech/i-alo` đang **tắt**. Muốn phát hành một bản:
   - Bật Actions.
   - Đẩy tag `vX.Y.Z` lớn hơn phiên bản đang chạy, hoặc chạy workflow bằng tay với `publish`.

## Hệ quả

- Tích cực:
  - Không còn đường nào thay bản đang chạy bằng bản build của người khác.
  - Không cài được tệp thiếu mã băm.
- Tiêu cực:
  - Ai chiếm được tài khoản GitHub `huaninstratech` có thể phát hành một bản độc hại tới mọi máy đang chạy app. Cần bật xác thực hai lớp cho tài khoản này.
  - Bản phát hành vẫn chưa được ký.
  - Khi repo chưa có bản phát hành nào, lượt kiểm tra báo "Không truy cập được máy chủ GitHub Releases API".
- Việc tiếp theo: ký bản build (Authenticode / minisign) và kiểm chữ ký trước khi cài.

## Phương án đã cân nhắc

| Phương án | Lý do không chọn |
| :--- | :--- |
| Tắt hẳn cập nhật | Phiên bản đầu của ADR này làm vậy; chủ bản build muốn app tự cập nhật từ repo của mình. |
| Dùng kho Gitea | Kho Gitea riêng tư, app phải mang token mới đọc được bản phát hành. |
| Cho chọn nguồn qua cấu hình | Mở đường để cấu hình trỏ ngược về một nguồn lạ; chưa có nhu cầu. |
