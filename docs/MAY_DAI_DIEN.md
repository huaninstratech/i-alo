# Dùng một tài khoản Zalo trên nhiều máy (máy đại diện)

Một máy tính luôn bật làm **máy đại diện**: chỉ máy này đăng nhập và nói chuyện với Zalo. Các máy tính khác chạy i-alo ở **chế độ client**, gửi mọi yêu cầu qua máy đại diện trong mạng riêng (Tailscale/Headscale hoặc LAN). Thiết kế chi tiết: [ADR 0004](adr/0004-gateway-remote-mode.md).

## 0. Cách nhanh: làm trong ứng dụng (từ bản 0.1.13)

Hai máy phải cùng một mạng riêng (cùng Wi-Fi/LAN, hoặc cùng Tailscale/Headscale).

**Trên máy đang đăng nhập Zalo (máy đại diện):**

1. Vào **Cài đặt → Tài khoản → Dùng tài khoản này trên máy khác**.
2. Chọn **Địa chỉ của máy này** rồi bấm **Bật**. i-alo tự bật lại mỗi lần mở.
3. Bấm **Tạo mã ghép đôi**. Mã 8 số dùng một lần, hết hạn sau 10 phút.

**Trên máy thứ 2:**

1. Mở i-alo. Ở màn hình đăng nhập, **không quét QR**; kéo xuống thẻ **Dùng tài khoản đã đăng nhập ở máy khác**.
2. Bấm **Quét mạng**, chọn máy vừa hiện ra. Nếu không thấy, nhập địa chỉ của máy đại diện vào ô bên dưới.
3. Nhập mã ghép đôi rồi bấm **Ghép đôi**. i-alo tự mở lại và dùng tài khoản qua máy đại diện.

**Lưu ý:**

- Quét mạng dò các máy cùng dải `/24` với từng địa chỉ mạng riêng của máy thứ 2, và các máy cùng tailnet khi máy có cài Tailscale. Chỉ các địa chỉ mạng riêng được dò.
- Không thấy máy đại diện: kiểm tra máy kia đã **Bật**, hai máy cùng mạng, và Windows Firewall trên máy đại diện cho phép cổng 17900.
- Địa chỉ Wi-Fi có thể đổi khi đổi mạng. Khi đó chọn lại địa chỉ trên máy đại diện và ghép đôi lại; dùng Tailscale thì địa chỉ không đổi.
- Thu hồi một máy: **Cài đặt → Tài khoản → Thiết bị đã ghép đôi → Thu hồi** trên máy đại diện. Bỏ ghép đôi trên máy thứ 2: **Cài đặt → Tài khoản → Bỏ ghép đôi và mở lại**.

Các mục dưới đây là cách làm bằng dòng lệnh, vẫn dùng được.

## 1. Trên máy đại diện

1. Mở i-alo và đăng nhập Zalo như bình thường, rồi thoát.
2. Lấy IP tailnet của máy (`tailscale ip -4`, ví dụ `100.64.0.13`).
3. Chạy lại i-alo kèm máy đại diện:

   ```powershell
   i-alo --gateway-listen 100.64.0.13
   ```

   Hoặc chạy không giao diện (máy chủ, máy luôn bật):

   ```powershell
   i-alo --gateway-listen 100.64.0.13 --gateway-only
   ```

   Cổng mặc định là `17900`. Máy đại diện **từ chối** lắng nghe trên `0.0.0.0` hay IP công khai.
4. Tạo mã ghép đôi (dùng một lần, hết hạn sau 10 phút):

   ```powershell
   i-alo --gateway-pair
   ```

Nếu máy đại diện dùng `--data-dir`, thêm cùng `--data-dir` vào mọi lệnh trên.

## 2. Trên mỗi máy client

Dùng một thư mục dữ liệu **riêng** cho chế độ client (i-alo từ chối ghi đè thư mục đang có phiên Zalo của chính nó):

```powershell
i-alo --data-dir "$env:LOCALAPPDATA\i-alo-client" --gateway-join http://100.64.0.13:17900 --pair-code 12345678
```

Sau đó mở ứng dụng với cùng thư mục:

```powershell
i-alo --data-dir "$env:LOCALAPPDATA\i-alo-client"
```

Cửa sổ dòng lệnh sẽ báo `Chế độ client: mọi yêu cầu Zalo đi qua máy đại diện …`.

## 3. Quản lý thiết bị (trên máy đại diện)

| Việc | Lệnh |
| :--- | :--- |
| Tìm máy đại diện trong mạng riêng (chạy trên máy client) | `i-alo --gateway-scan` |
| Xem thiết bị đã ghép đôi | `i-alo --gateway-devices` |
| Thu hồi một thiết bị (mất máy, đổi máy) | `i-alo --gateway-revoke <id>` |
| Bỏ ghép đôi trên máy client | `i-alo --data-dir <thư mục client> --gateway-leave` |

## Giới hạn hiện tại

- Gọi thoại/video và đồng bộ lịch sử từ điện thoại chưa dùng được trên máy client.
- Ảnh/tệp vẫn tải thẳng từ máy client; một số tệp cần cookie có thể tải lỗi.
- Máy client chỉ thấy tài khoản đang mở trên máy đại diện. Khi phiên hết hạn, đăng nhập lại **trên máy đại diện**.
- Tin nhắn đến lúc máy client tắt không được đẩy lại trực tiếp; mở hội thoại để tải lịch sử.

## Bảo mật

- Cookie đăng nhập (`zpw_sek`) không bao giờ rời máy đại diện. Máy client chỉ giữ khoá mã hoá tham số và một token thiết bị.
- Máy đại diện chỉ lưu bản băm SHA-256 của token, và chỉ chuyển tiếp tới tên miền của Zalo qua `https`.
- Mất máy client: chạy `--gateway-revoke` ngay trên máy đại diện.
- `GET /v1/discover` trả lời không cần token, để máy thứ 2 quét thấy: chỉ gồm tên máy và việc có mã ghép đôi đang chờ hay không, không có thông tin tài khoản.
