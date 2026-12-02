# ADR 0004: Chế độ máy đại diện (gateway) cho nhiều thiết bị

- **Trạng thái:** Đề xuất (Proposed)
- **Ngày:** 2026-11-30

## Bối cảnh

Một tài khoản Zalo chỉ nên có **một** phiên PC và **một** WebSocket `zpw_ws` cùng lúc: phiên thứ hai đăng nhập ở máy khác sẽ đá phiên trước, và nhiều IP dùng chung một `zpw_sek` dễ bị Zalo đánh dấu. Người dùng muốn mở cùng một tài khoản trên nhiều máy tính trong tailnet (Tailscale/Headscale) mà vẫn chỉ có một máy nói chuyện với Zalo.

Mọi giao tiếp với Zalo trong mã nguồn đi qua ba điểm: `Session::send` / `Session::post_multipart` (`src/session.rs`) cho HTTP, `socket::spawn` (`src/socket.rs`) cho WebSocket, và một vài lệnh tải media trực tiếp. Giao diện (`src/gui*`) không gọi Zalo trực tiếp.

## Quyết định

1. **Máy đại diện** (`--gateway-listen <IP>[:17900]`, chạy kèm GUI hoặc `--gateway-only` không giao diện) giữ phiên Zalo duy nhất và mở `src/gateway.rs`:
   - `POST /v1/pair` — đổi mã ghép đôi 8 số (dùng một lần, hết hạn 10 phút, tối đa 5 lần sai) lấy token thiết bị và bản sao phiên **không có `zpw_sek`**.
   - `POST /v1/relay` — chuyển tiếp một request (`x-ctdoz-method`, `x-ctdoz-url`, thân nguyên bản) tới Zalo, tự gắn cookie, trả về status gốc trong `x-ctdoz-status` và thân nguyên bản.
   - `GET /v1/events` — WebSocket phát mọi `WsEvent` đã giải mã của socket đang hoạt động (phát lại sự kiện `AUTHEN` gần nhất cho thiết bị mới vào); khung nhị phân từ thiết bị được đẩy vào socket Zalo qua `socket::send_raw_frame`.
   - `GET /v1/health`.
   - `GET /v1/discover` (không cần token) — trả `app`, tên máy và `pairing` (có mã ghép đôi đang chờ hay không). Dùng cho bước quét mạng; không chứa thông tin tài khoản.
2. **Thiết bị client** (`--gateway-join <url> --pair-code <mã>` trên một `--data-dir` riêng) lưu `gateway_client.json`; `Session::load_from_file` gắn `Session::remote`. Khi đó `send` / `post_multipart` đi qua relay, `socket::spawn` nối tới `/v1/events`, còn `zpw_sek` chỉ là giá trị giữ chỗ `via-gateway`. Giao diện, SQLite và cache trên thiết bị giữ nguyên.
3. **Bảo mật:**
   - Chỉ lắng nghe trên loopback, LAN riêng, dải tailnet `100.64.0.0/10` hoặc IPv6 ULA; từ chối `0.0.0.0`/`::`/IP công khai.
   - Mọi endpoint trừ `/v1/pair` cần `Authorization: Bearer <token>`; máy đại diện chỉ lưu SHA-256 của token (`gateway_devices.json`), so sánh thời gian hằng; thu hồi bằng `--gateway-revoke`.
   - Relay chỉ tới `https` trên `zalo.me`, `zaloapp.com`, `zdn.vn`, `zadn.vn` theo tên miền (không IP, không userinfo, chỉ cổng 443) — chặn SSRF và rò cookie.
   - Không có CORS; thân request tối đa 64 MiB; header phải đến trong 15 giây.
   - Server HTTP dùng `hyper` thay vì tự parse (bài học từ `api_mcp.rs`).

**Bổ sung 2026-12-02 — ghép đôi không cần dòng lệnh:**

- Máy đại diện bật trong Cài đặt (lưu `gateway_listen_ip`, chỉ nhận địa chỉ mạng riêng của chính máy) và tạo mã ghép đôi ở đó.
- Máy thứ 2 quét mạng ở màn hình đăng nhập (`gateway_discovery::scan`): dò `GET /v1/discover` trên cổng 17900 của dải `/24` quanh mỗi địa chỉ mạng riêng của máy, cộng các máy cùng tailnet do `tailscale status --json` liệt kê; tối đa 1.024 địa chỉ, 64 kết nối cùng lúc. Chỉ dò địa chỉ RFC 1918 và `100.64.0.0/10`.
- Ghép đôi xong, app tự mở lại bằng cơ chế tiếp quản khoá một-cửa-sổ (`I_ALO_RELAUNCH_AFTER_UPDATE`).
- Đánh đổi: `/v1/discover` cho mọi máy trong mạng riêng biết tên máy đại diện. Trước đó phản hồi 401 của các đường dẫn khác đã để lộ sự có mặt của máy đại diện, nên phần lộ thêm chỉ là tên máy.

## Hệ quả

- Tích cực: một IP và một WebSocket với Zalo; cookie đăng nhập không rời máy đại diện; thêm máy mới không cần quét QR; giao diện không phải viết lại.
- Tiêu cực / giới hạn hiện tại:
  - Thiết bị vẫn giữ khoá mã hoá tham số (`zpw_enk`, `secret_key`) vì `chat.rs` tự mã hoá/giải mã ~75 chỗ.
  - Gọi thoại/video, đồng bộ lịch sử từ điện thoại (Sync V2) và các lệnh tự gắn `zpw_sek` (`call.rs`, `history_sync.rs`) chưa đi qua máy đại diện nên không dùng được trên client.
  - Tải media/CDN vẫn đi thẳng từ thiết bị (lộ IP thiết bị với CDN của Zalo; tệp nào cần cookie có thể tải lỗi).
  - Thiết bị chỉ thấy tài khoản đang mở trên máy đại diện; hết phiên phải đăng nhập lại **trên máy đại diện**.
  - Sự kiện đến khi thiết bị đang tắt không được phát lại; thiết bị lấy lại lịch sử qua API như bình thường.
- Việc tiếp theo: chặn tính năng gọi/Sync V2 trong giao diện client; chuyển tải media qua relay; web client cho điện thoại.

## Phương án đã cân nhắc

| Phương án | Lý do không chọn |
| :--- | :--- |
| Đưa kênh `WorkerCmd` / `GuiEvent` (70 + 89 biến thể) qua mạng | Giao diện mở SQLite trực tiếp ~45 chỗ và truyền `egui::ColorImage`; phải sửa phần lớn GUI. |
| Chép nguyên `session.json` sang mọi máy, dùng máy đại diện làm proxy HTTP | Cookie nằm trên mọi máy; mỗi máy mở WebSocket riêng nên đá lẫn nhau. |
| Proxy `CONNECT` | Không gắn được cookie vào HTTPS nếu không giải mã TLS. |
| Tự parse HTTP như `api_mcp.rs` | Đợt đánh giá bảo mật 2026-11-30 tìm thấy lỗi ở bộ parse tự viết. |
