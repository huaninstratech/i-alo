# Dùng một tài khoản Zalo trên nhiều máy (máy đại diện)

Một máy tính luôn bật làm **máy đại diện**: chỉ máy này đăng nhập và nói chuyện với Zalo. Các máy tính khác chạy ctdozlite ở **chế độ client**, gửi mọi yêu cầu qua máy đại diện trong mạng riêng (Tailscale/Headscale hoặc LAN). Thiết kế chi tiết: [ADR 0004](adr/0004-gateway-remote-mode.md).

## 1. Trên máy đại diện

1. Mở ctdozlite và đăng nhập Zalo như bình thường, rồi thoát.
2. Lấy IP tailnet của máy (`tailscale ip -4`, ví dụ `100.64.0.13`).
3. Chạy lại ctdozlite kèm máy đại diện:

   ```powershell
   ctdozlite --gateway-listen 100.64.0.13
   ```

   Hoặc chạy không giao diện (máy chủ, máy luôn bật):

   ```powershell
   ctdozlite --gateway-listen 100.64.0.13 --gateway-only
   ```

   Cổng mặc định là `17900`. Máy đại diện **từ chối** lắng nghe trên `0.0.0.0` hay IP công khai.
4. Tạo mã ghép đôi (dùng một lần, hết hạn sau 10 phút):

   ```powershell
   ctdozlite --gateway-pair
   ```

Nếu máy đại diện dùng `--data-dir`, thêm cùng `--data-dir` vào mọi lệnh trên.

## 2. Trên mỗi máy client

Dùng một thư mục dữ liệu **riêng** cho chế độ client (ctdozlite từ chối ghi đè thư mục đang có phiên Zalo của chính nó):

```powershell
ctdozlite --data-dir "$env:LOCALAPPDATA\ctdozlite-client" --gateway-join http://100.64.0.13:17900 --pair-code 12345678
```

Sau đó mở ứng dụng với cùng thư mục:

```powershell
ctdozlite --data-dir "$env:LOCALAPPDATA\ctdozlite-client"
```

Cửa sổ dòng lệnh sẽ báo `Chế độ client: mọi yêu cầu Zalo đi qua máy đại diện …`.

## 3. Quản lý thiết bị (trên máy đại diện)

| Việc | Lệnh |
| :--- | :--- |
| Xem thiết bị đã ghép đôi | `ctdozlite --gateway-devices` |
| Thu hồi một thiết bị (mất máy, đổi máy) | `ctdozlite --gateway-revoke <id>` |
| Bỏ ghép đôi trên máy client | `ctdozlite --data-dir <thư mục client> --gateway-leave` |

## Giới hạn hiện tại

- Gọi thoại/video và đồng bộ lịch sử từ điện thoại chưa dùng được trên máy client.
- Ảnh/tệp vẫn tải thẳng từ máy client; một số tệp cần cookie có thể tải lỗi.
- Máy client chỉ thấy tài khoản đang mở trên máy đại diện. Khi phiên hết hạn, đăng nhập lại **trên máy đại diện**.
- Tin nhắn đến lúc máy client tắt không được đẩy lại trực tiếp; mở hội thoại để tải lịch sử.

## Bảo mật

- Cookie đăng nhập (`zpw_sek`) không bao giờ rời máy đại diện. Máy client chỉ giữ khoá mã hoá tham số và một token thiết bị.
- Máy đại diện chỉ lưu bản băm SHA-256 của token, và chỉ chuyển tiếp tới tên miền của Zalo qua `https`.
- Mất máy client: chạy `--gateway-revoke` ngay trên máy đại diện.
