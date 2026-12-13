# Changelog

Mọi thay đổi đáng chú ý của `i-alo` (trước đây là `ctdozlite`) được ghi nhận tại tệp này theo chuẩn [Keep a Changelog](https://keepachangelog.com/vi/1.1.0/) và [Semantic Versioning](https://semver.org/).
Xem thêm quy ước tại [ADR 0003 — Chính sách Changelog & Release Notes](docs/adr/0003-changelog-policy.md).

## [Unreleased]

## [0.1.15] - 2026-12-13

### Fixed (Sửa lỗi)
- **Ghép đôi máy đại diện (LAN / Tailscale):** cho phép ghép đôi đè lên `session.json` đã hết hạn (`expired_at`) hoặc chưa đăng nhập xong (`login.is_none()`), định tuyến luồng **Thêm tài khoản** sang ghép đôi theo hồ sơ cửa sổ mới (`GatewayJoinProfile`), và kiểm tra thư mục trước khi tiêu thụ mã ghép đôi 8 số.
- **Cập nhật tự động (Auto-update) bản portable trên thư mục chỉ đọc:** khi không thể ghi đè trực tiếp trong thư mục cài đặt và tải về `Downloads`, tự động truyền lại tham số khởi chạy + `I_ALO_RELAUNCH_AFTER_UPDATE=1` và đóng bản cũ để bàn giao khóa `i-alo.lock` sạch sẽ.

## [0.1.14] - 2026-12-13

### Added (Tính năng mới)
- **Tích hợp AI Gemma / Google Gemini (`v1beta`) & tóm tắt hội thoại:**
  - Hỗ trợ endpoint Google Gemini (`generativelanguage.googleapis.com/v1beta`), tách việc và tóm tắt/tổng hợp nội dung cuộc trò chuyện trực tiếp trong ứng dụng.
- **Di chuyển lịch sử từ Zalo PC cũ sang i-alo (`zalo_pc_migrate`):**
  - Tự động phát hiện thư mục dữ liệu Zalo Desktop (`Index.db`, `Message/*.db`, `-wal`) kèm banner 1-click ở thanh bên và trong Cài đặt → Đồng bộ tin nhắn.
  - Hỗ trợ khôi phục `dkey` từ LevelDB (`z_ecrp_`), giải mã SQLCipher v4 + WAL và chuyển toàn bộ đoạn chat 1-1 lẫn nhóm (`g<id>`) vào DB mới của i-alo.
- **Tab Cài đặt → Mạng LAN:**
  - Hiển thị dải mạng `/24` cục bộ + Tailscale, quét máy tính đang mở i-alo trong mạng LAN và hỗ trợ ghép đôi sang cửa sổ/hồ sơ mới ngay trên máy đang đăng nhập.

### Changed (Thay đổi)
- **Giao diện & Font chữ:**
  - Tích hợp bộ font mặc định `Inter v4.1` (`Inter-Light` / `Inter-Medium`), bổ sung tuỳ chọn `Segoe UI` mảnh giống Zalo trong Cài đặt → Giao diện, tinh chỉnh khoảng cách, đổ bóng và thanh cuộn kiểu WinUI.

### Fixed (Sửa lỗi)
- **Biểu tượng (Lucide icons):** Loại bỏ 2.980 glyph PUA (`U+E000..=U+F8FF`) trong `Inter` gây đè 31 biểu tượng (mic thu âm, tìm kiếm, cài đặt, chuông, mây…) và tách `font_family_lucide()` riêng.
- **Icon thanh tác vụ Windows (Taskbar):** Tắt ghi đè icon mặc định `"e"` của `eframe` trên Windows, đồng bộ `GCLP_HICON`/`GCLP_HICONSM` và `WM_SETICON` để hiển thị icon `i-alo` sắc nét.
- **Đồ họa & đồng bộ:** Sửa lỗi vùng đen do MSAA trên một số GPU Windows, sửa tràn chiều rộng banner thanh bên, chuẩn hoá ID nhóm `'g'` và gộp batch `poll_new_messages`.

## [0.1.13] - 2026-12-02

### Added (Tính năng mới)
- **Dùng một tài khoản trên nhiều máy không cần dòng lệnh** (chi tiết: `docs/MAY_DAI_DIEN.md`):
  - **Máy đang đăng nhập:** Cài đặt → Tài khoản → **Dùng tài khoản này trên máy khác**: bật máy đại diện trên một địa chỉ mạng riêng, tạo mã ghép đôi, xem và thu hồi thiết bị.
  - **Máy thứ 2:** ở màn hình đăng nhập có thẻ **Dùng tài khoản đã đăng nhập ở máy khác**: bấm **Quét mạng** để tìm máy đại diện, chọn máy, nhập mã, rồi app tự mở lại.
  - Quét mạng chỉ dò địa chỉ mạng riêng (LAN và Tailscale/Headscale). Không thấy máy thì vẫn nhập địa chỉ bằng tay được.
  - Máy đại diện trả lời bước quét bằng tên máy và trạng thái "đang chờ ghép đôi", không kèm thông tin tài khoản.

## [0.1.12] - 2026-12-02

### Added (Tính năng mới)
- **Trần token AI mỗi ngày** (Cài đặt → Tiện ích → AI tách công việc):
  - Khi tổng token trong ngày chạm trần, AI ngừng tách việc và tóm tắt cho tới ngày hôm sau, hoặc tới khi bạn nâng trần. Không có yêu cầu nào được gửi đi trong lúc bị chặn.
  - Mặc định 2.000.000 token mỗi ngày, áp dụng cả cho máy đã cài từ trước. Đặt 0 để bỏ trần.
  - Token của lần AI trả lời nhưng không đọc được cũng được tính, gồm cả lần thử lại.
  - Nhà cung cấp không báo số token thì app ước lượng từ độ dài nội dung gửi đi (2 ký tự ≈ 1 token).
- **Nhật ký AI** ngay dưới các giới hạn: 100 lần chạy gần nhất trong 30 ngày, mỗi lần ghi thời điểm, hội thoại, kết quả, số tin đã đọc, số token và model. Phía trên có số token đã dùng hôm nay và số lượt gọi trong giờ này.

### Fixed (Sửa lỗi)
- **Cập nhật trong ứng dụng xong, app đóng rồi không tự mở lại** (có từ bản 0.1.7):
  - Nguyên nhân: bản mới được gọi lên khi bản cũ còn giữ khoá "mỗi thư mục dữ liệu một cửa sổ", nên bản mới coi mình là lần mở thứ hai và thoát; rồi bản cũ cũng đóng.
  - Nay bản mới chờ bản cũ thoát (tối đa 30 giây) rồi tiếp quản và mở cửa sổ như thường.
  - Trên Windows, bản 0.1.12 tự nhận ra mình vừa được bản cũ cập nhật, nên lần cập nhật từ 0.1.7–0.1.11 lên 0.1.12 đã tự mở lại.
  - Trên Linux (AppImage), lần cập nhật đầu tiên lên 0.1.12 vẫn phải mở lại bằng tay; từ lần sau app tự mở lại.

## [0.1.11] - 2026-12-01

### Changed (Thay đổi)
- **Phông chữ mặc định trên Windows là Segoe UI, cùng font với Zalo PC**, thay cho Be Vietnam Pro:
  - Chữ hẹp và quen mắt hơn; cỡ chữ tin nhắn tương đương 15 px như Zalo.
  - Tiêu đề hội thoại, tên hội thoại chưa đọc và tiêu đề trang Công việc dùng nét đậm thật (Semibold).
  - Máy đang để "Mặc định" tự chuyển sang Segoe UI. Muốn giữ font cũ: **Cài đặt → Giao diện → Phông chữ hiển thị → Be Vietnam Pro**.
  - macOS và Linux vẫn dùng Be Vietnam Pro.

### Fixed (Sửa lỗi)
Các lỗi tìm được khi thử bản 0.1.10 trên tài khoản thật:
- **«Đến tin gốc» báo "Chưa tải tin nhắn gốc"** với việc có tin gốc cũ: app nay tự đọc lịch sử đã lưu trên máy rồi nhảy tới đúng tin. Không gọi máy chủ Zalo.
- **Mục «@ Nhắc tên tôi» trống** dù việc đến từ tin có nhắc tên bạn: các việc đang mở tạo từ trước bản 0.1.10 được gắn lại nhãn **@ Nhắc tôi** khi mở app.
- **Giao diện sáng: chữ trắng trên nền sáng, không đọc được** ở mục đang chọn của tab Danh bạ và trên ba nút trong Cài đặt → Đồng bộ tin nhắn. Nguyên nhân chung đã sửa ở theme, nên các nhãn đậm khác cũng hết lỗi này.
- **Tường nhà:** không còn hiện "Sinh nhật: 01/01/1970" cho tài khoản không công khai ngày sinh; thẻ hoạt động có ngày vô lý (ví dụ năm 2411) nay ghi "Hoạt động gần đây" và không còn chen lên đầu dòng thời gian.
- **Thông báo "… được … thêm vào nhóm / duyệt vào nhóm"** hiện thành dòng thông báo ở giữa, không còn vẽ thành bong bóng chat.

## [0.1.10] - 2026-12-01

### Added (Tính năng mới)
- **Tab Công việc dạng Kanban:**
  - Bố cục giống tab Tin nhắn: thanh bên trái là các nhóm việc kèm số liệu, bên phải là bảng bốn cột **Cần làm → Đang làm → Xong → Bỏ qua**.
  - Kéo thả thẻ giữa các cột, hoặc dùng nút trên thẻ. Thẻ quá hạn có viền đỏ; lọc được theo Quá hạn / Hôm nay.
  - Cột **Bỏ qua** thu gọn sẵn; bấm **Mở** để xem lại việc đã bỏ qua.
- **Gom việc theo khách hàng bằng tag:**
  - Gắn cùng một tag cho nhiều nhóm Zalo của một khách (chuột phải hội thoại → **Gắn tag khách hàng…**). Việc cũ và việc mới của các nhóm đó tự gom về một dòng, có đếm cần làm / đang làm / quá hạn.
  - Hội thoại chưa gắn tag tự là một nhóm riêng.
  - Thanh bên xếp tag trước, hội thoại sau, theo tên. Gắn tag cho hội thoại đang xem thì bảng chuyển theo sang tag đó.
- **Nối với nhắc tên (@mention):** tin có `@tên bạn` hoặc `@All` được báo cho AI là việc của bạn. Việc tạo từ tin đó có nhãn **@ Nhắc tôi** và nằm trong mục **@ Nhắc tên tôi**.

### Changed (Thay đổi)
- Cơ sở dữ liệu tin nhắn lên schema 5 (thêm cột cho Kanban và bảng tag). Bản i-alo cũ hơn sẽ từ chối mở dữ liệu đã nâng cấp.

### Fixed (Sửa lỗi)
- **AI tách công việc báo "Phản hồi AI không hợp lệ: không đọc được JSON"** khi dùng DeepSeek V4.1 Flash:
  - Đây là model suy luận: phần suy nghĩ ẩn tính chung vào `max_tokens`. Với giới hạn 2000, đôi khi model dùng hết vào suy nghĩ và không trả lời gì.
  - Giới hạn nay là 8000 cho tách việc và 4000 cho tóm tắt. Nếu vẫn hết, app báo "AI dùng hết giới hạn token" thay vì "không đọc được JSON".
- **Bản tóm tắt AI hiện ký hiệu Markdown** (`**`, `#`): nay được bỏ đi, chỉ còn chữ thường.
- Cài đặt chung ghi "Khởi động i-alo khi mở máy" (trước đây ghi nhầm "Zalo").
- Trang Công việc không còn giữ dòng "AI lỗi …" của lượt trước sau khi một lượt sau đã thành công.

## [0.1.9] - 2026-12-01

### Changed (Thay đổi)
- **Icon mới của i-alo:** bong bóng chat trắng có chữ "i" và sóng "a lô" trên nền xanh, thay biểu tượng chữ "Z" cũ. Áp dụng cho cửa sổ, thanh tác vụ, exe, trình cài Windows, gói Linux và macOS. Nguồn vector: `src/assets/app_icon.svg`.
- **Giao diện sáng là mặc định:**
  - Lần mở đầu tiên sau khi cập nhật, máy đang dùng giao diện tối tự chuyển sang sáng (chỉ một lần). Vẫn chọn lại "Tối" được trong Cài đặt → Giao diện.
  - Màu nhấn đổi sang xanh thương hiệu i-alo `#2563EB`, lấy từ icon, thay cho xanh Zalo.
- **Bỏ tên cũ ctdoz trong giao diện:**
  - Biến môi trường cho AI đổi thành `I_ALO_LLM_BASE_URL` / `I_ALO_LLM_API_KEY` / `I_ALO_LLM_MODEL`. Tên cũ `CTDOZ_*` vẫn được đọc nếu chưa đặt tên mới.
  - Tệp tạm khi cập nhật đổi thành `.i-alo-update-*`.
  - Dòng bản quyền của exe và trình cài ghi i-alo. Tên tác giả gốc ctdozlite vẫn được giữ, vì giấy phép MIT/Apache yêu cầu.

## [0.1.8] - 2026-12-01

### Fixed (Sửa lỗi)
- Mở app không khôi phục được `session.json` thì app thử lại vài lần, sau đó ghi lý do vào `sync_debug.log` thay vì im lặng chuyển sang màn hình QR.
- **Đồng bộ tin nhắn từ điện thoại Android báo "Điện thoại báo lỗi đồng bộ":**
  - App coi mọi sự kiện `transfer_error` là lỗi. Thực ra điện thoại dùng sự kiện này để báo trạng thái "đang hoạt động" / "đang chạy nền". Nay app xử lý giống Zalo PC: chỉ `error_code` khác 0 mới là lỗi.
  - Chỉ nhận sự kiện của đúng yêu cầu đồng bộ do máy này gửi (khớp `pc_name` và khoá công khai). Không còn nhận nhầm sự kiện của Zalo PC cài cùng máy, hay sự kiện cũ được gửi lại mỗi lần đăng nhập.
  - Mỗi lần bắt đầu đồng bộ, Zalo gửi lại sự kiện của lần trước (gói cũ đã hết hạn, mã lỗi -1). App bỏ qua chúng vì xoá yêu cầu cũ trước khi gửi yêu cầu mới. Trước đây lỗi này làm lần đồng bộ thứ hai báo thất bại.
  - Đã thử với điện thoại Android thật: lần đầu nhập 1788 tin; các lần sau báo đủ, không trùng tin.
  - `sync_debug.log` ghi thêm mã trạng thái, mã lỗi, số tin đọc và số tin mới của gói, cùng kết quả báo xong cho điện thoại. Dòng chẩn đoán xem trước tin nhắn chỉ ghi một lần cho mỗi tin, thay vì mỗi giây.
  - Ghi chú dịch ngược: [re-notes/45](re-notes/45_phone_sync_v1_events.md).

## [0.1.7] - 2026-12-01

### Added (Tính năng mới)
- **Tóm tắt hội thoại bằng AI thật:**
  - Nút **✨ Tóm tắt bằng AI** trong ngăn nhóm thay cho nút "sắp có". Cũng có ở menu chuột phải hội thoại và mục **Công việc**.
  - AI đọc tối đa 80 tin gần nhất và tóm theo chủ đề, điều đã thống nhất, việc cần làm, câu hỏi còn mở.
  - Cửa sổ kết quả có Sao chép, Tóm tắt lại, và Lưu vào ghi chú nhóm.
  - Chỉ chạy với hội thoại đã bật AI; chưa bật thì app hỏi đồng ý trước. Xem [ADR 0007](docs/adr/0007-ai-tasks-from-conversations.md).

### Fixed (Sửa lỗi)
- **Mở lại app phải đăng nhập lại** khi một bản i-alo đang chạy ẩn dưới khay:
  - Nếu tệp khoá `i-alo.lock` đang bị chương trình khác giữ (trình cài đặt, phần mềm diệt virus), app chờ tối đa 3 giây thay vì chạy luôn mà không có khoá.
  - Bản phải chạy không khoá vẫn được lần mở sau nhận ra. Bấm biểu tượng sẽ gọi cửa sổ đang chạy lên, không mở thêm bản thứ hai dùng chung phiên Zalo.

## [0.1.6] - 2026-12-01

### Added (Tính năng mới)
- **AI tách công việc từ hội thoại:**
  - Chuột phải một hội thoại → **Bật AI tách công việc**. AI chỉ đọc văn bản và tên người gửi của những hội thoại bạn bật, và không bao giờ tự gửi tin.
  - Kết quả nằm ở mục **Công việc** trên thanh bên trái: bộ lọc, Xong / Bỏ qua / Sửa hạn / Đến tin gốc, nhắc khi đến hạn, tuỳ chọn tự gắn nhãn hội thoại.
  - Xem [ADR 0007](docs/adr/0007-ai-tasks-from-conversations.md).
- **DeepSeek qua gói OpenCode Go:** nút cài sẵn trong Cài đặt → Tiện ích → Trợ lý AI (model `deepseek-v4.1-flash`).
- **Lưu trữ đám mây IDrive e2** (Cài đặt → Lưu trữ đám mây), xem [ADR 0008](docs/adr/0008-idrive-e2-media-and-backup.md):
  - Kiểm tra kết nối 5 bước, gồm cả bước chứng minh bucket riêng tư.
  - Tự chép ảnh, ghi âm, tài liệu, video lên e2. Khi link Zalo hết hạn, app tự lấy bản trên e2.
  - Sao lưu tin nhắn đã mã hoá AES-256-GCM, có khoá khôi phục, tự sao lưu định kỳ, khôi phục kiểu gộp.

### Changed (Thay đổi)
- API key AI lưu trong kho khoá hệ điều hành (Windows Credential Manager) và tự chuyển ra khỏi `app_settings.json`. Nên đổi key sau lần cập nhật này. Xem [ADR 0006](docs/adr/0006-os-credential-storage.md).
- "Kiểm tra kết nối" AI gửi yêu cầu thật và báo model cùng độ trễ.
- Cấu hình AI trong Cài đặt được dùng cho cả agent dòng lệnh và giao diện dòng lệnh.

### Security (Bảo mật)
- Cơ sở dữ liệu tin nhắn từ chối mở khi được tạo bởi bản i-alo mới hơn. Mỗi bước nâng cấp chạy trong một transaction.
- Ảnh hết hạn (1–2 px) không còn bị lưu vào cache vĩnh viễn.

## [0.1.5] - 2026-12-01

Bản phát hành đầu tiên dưới tên **i-alo**, tách từ ctdozlite v0.1.4 của ctdoteam1110.

### Added (Tính năng mới)
- **Chế độ máy đại diện (gateway):** chỉ một máy giữ phiên Zalo. Các máy khác trong LAN hoặc tailnet dùng chung tài khoản sau khi ghép đôi bằng mã 8 số (`--gateway-listen`, `--gateway-pair`, `--gateway-join`). Cookie đăng nhập không rời máy đại diện. Xem [docs/MAY_DAI_DIEN.md](docs/MAY_DAI_DIEN.md) và [ADR 0004](docs/adr/0004-gateway-remote-mode.md).

### Changed (Thay đổi)
- **Đổi tên thành i-alo:** tên file chạy là `i-alo`; tên thư mục dữ liệu, gói cài và bundle ID cũng đổi. Biến môi trường đổi từ `CTDOZLITE_*` sang `I_ALO_*`.
- **Chỉ nhận cập nhật từ [huaninstratech/i-alo](https://github.com/huaninstratech/i-alo/releases):** app không bao giờ hỏi repo gốc, và chỉ cài khi bản phát hành công bố mã SHA-256 khớp với tệp tải về. Xem [ADR 0005](docs/adr/0005-own-release-feed.md).

### Security (Bảo mật)
- Nút phát tin nhắn thoại không còn mở tệp có tên hoặc đuôi do người gửi đặt. Trước đây một tệp `.hta` gửi tới có thể chạy được.
- Văn bản dạng `local://\\máy\thư-mục` trong tin nhắn không còn khiến Windows mở đường dẫn SMB, nên không lộ mã băm NTLM.

## [0.1.4] - 2026-11-28

### Added (Tính năng mới & Đóng góp cộng đồng)
- **Khóa ứng dụng bằng mã PIN 4 số (App Lock) (`src/app_lock.rs`, `src/gui/app_lock_ui.rs`, [#110](https://github.com/ctdoteam1110/ctdozlite/issues/110), [#211](https://github.com/ctdoteam1110/ctdozlite/issues/211)):** Bổ sung màn hình khóa PIN 4 số, modal thiết lập nhanh, nút khóa nhanh trên thanh tiêu đề (`Ctrl+L`), tự khóa khi rảnh/ngủ máy, ẩn nội dung thông báo khi khóa, cách ly cuộc gọi đến và sửa con trỏ nhập nhanh 4 ô PIN.
- **Trình quản lý bộ nhớ 3 tầng (Storage Manager) (`src/storage_manager.rs`, `src/gui/modals.rs`):** Quét và phân tách dung lượng dữ liệu gốc, media, bộ đệm và tệp hệ thống; hỗ trợ dọn dẹp an toàn và di chuyển thư mục lưu trữ (`relocate_storage_root`), đồng thời chuyển toàn bộ bộ kiểm thử ra khỏi `src/` vào thư mục `tests/`.
- **Chế độ thu gọn xuống khay hệ thống Windows (Close-to-Tray) ([PR #213](https://github.com/ctdoteam1110/ctdozlite/pull/213) bởi @Leoaxo098):** Cho phép đóng cửa sổ thu gọn xuống khay hệ thống Windows kèm thông báo tray tuân thủ chế độ ẩn nội dung, đồng thời sửa lỗi lưu `app_settings.json` trước khi đăng nhập.
- **Nút thả tim nhanh (`❤️`) & Tô sáng `@mention` chính xác theo UTF-16 ([PR #174](https://github.com/ctdoteam1110/ctdozlite/pull/174) bởi @minhngoc2512):** Thêm nút thả tim nhanh trực tiếp trên thanh hover tin nhắn; đọc chính xác vị trí `pos`/`len` UTF-16 từ metadata kèm kiểm tra ranh giới từ (`@An` không tô nhầm `@Anh`) và giữ fallback 5 từ tiếng Việt.
- **Chặn mở trùng cửa sổ theo thư mục dữ liệu ([PR #182](https://github.com/ctdoteam1110/ctdozlite/pull/182) bởi @minhngoc2512):** Đảm bảo mỗi thư mục dữ liệu chỉ chạy một tiến trình GUI duy nhất trên Linux/macOS và tự bật lại cửa sổ đang mở.

### Fixed (Sửa lỗi & Ổn định giao diện / đa nền tảng)
- **Giữ nguyên kích thước & tỷ lệ media khi đang tải + Vanish Tombstone ([PR #192](https://github.com/ctdoteam1110/ctdozlite/pull/192) bởi @minhngoc2512):** Lưu `media_size` vào SQLite, giữ chỗ đúng tỷ lệ cho ảnh/video/sticker/link để triệt tiêu nhảy thanh cuộn khi tải ảnh, và gia cố `VANISH_TOMBSTONE_JSON` cho tin nhắn tự xóa.
- **Sửa lỗi đa nền tảng Linux/macOS ([PR #207](https://github.com/ctdoteam1110/ctdozlite/pull/207), [PR #208](https://github.com/ctdoteam1110/ctdozlite/pull/208) bởi @ziq3):** Thoát ứng dụng sạch khi đóng cửa sổ trên Linux Wayland thay vì ẩn mất cửa sổ; chỉ hiển thị corner popup tùy chỉnh trên Windows để Linux/macOS dùng thông báo gốc hệ điều hành.
- **Triệt tiêu treo/giật giao diện & sửa lỗi hiển thị ([#156](https://github.com/ctdoteam1110/ctdozlite/issues/156), [#203](https://github.com/ctdoteam1110/ctdozlite/issues/203), [#205](https://github.com/ctdoteam1110/ctdozlite/issues/205), [#206](https://github.com/ctdoteam1110/ctdozlite/issues/206)):** Khắc phục deadlock khi double-click trả lời tin nhắn, lỗi menu chuột phải, nhấp nháy cuộn khung chat & texture thrashing; giữ đúng tỷ lệ ảnh và tên tác giả ở Nhật ký/Feed; hiển thị rõ nhãn trích dẫn ảnh/media; chuẩn hóa ID tắt thông báo nhóm; sửa tìm FFmpeg Windows & bảo vệ texture video cuộc gọi.

### Vinh danh đóng góp mới trong v0.1.4
- **@minhngoc2512:** [PR #192](https://github.com/ctdoteam1110/ctdozlite/pull/192) (giữ kích thước media & vanish tombstone), [PR #174](https://github.com/ctdoteam1110/ctdozlite/pull/174) (nút thả tim nhanh & `@mention` UTF-16), [PR #182](https://github.com/ctdoteam1110/ctdozlite/pull/182) (single-instance GUI).
- **@Leoaxo098:** [PR #213](https://github.com/ctdoteam1110/ctdozlite/pull/213) (Windows close-to-tray & pre-login settings), [PR #212](https://github.com/ctdoteam1110/ctdozlite/pull/212) (báo cáo & đề xuất sửa nhảy cuộn ảnh).
- **@ziq3:** [PR #207](https://github.com/ctdoteam1110/ctdozlite/pull/207) (Wayland quit-on-close), [PR #208](https://github.com/ctdoteam1110/ctdozlite/pull/208) (corner popup Windows-only), [PR #209](https://github.com/ctdoteam1110/ctdozlite/pull/209) (phát hiện deadlock double-click reply).

## [0.1.3] - 2026-11-23

### Added (Tính năng mới & Cộng đồng PRs)
- **Dual Sync di động iOS V2 + tự động chuyển Android V1 (`src/history_sync.rs`, `src/socket.rs`, `src/chat.rs`, [#155](https://github.com/ctdoteam1110/ctdozlite/issues/155), [#200](https://github.com/ctdoteam1110/ctdozlite/issues/200)):** Thử Sync V2 (`cmd 590`) trước và thăm dò 5,5 giây; nếu điện thoại Android không phản hồi sẽ tự động dọn phiên V2 (`cmd 591`) và kích hoạt Sync V1 (`pull_mobile_msg` `cmd 12000`). Đệm tối đa 32 khung WebSocket gửi đi trước khi `authed` hoàn tất (khắc phục lỗi vừa mở app bấm Đồng bộ bị rơi mất gói `cmd 590` và kẹt ở 10%), đồng thời loại bỏ lời gọi HTTP `12888` cũ không còn dùng ở Zalo PC.
- **Tích hợp 17 PR cộng đồng & cải tiến nền tảng từ `main`:**
  - **Linux XDG Data Dir & Tray Icon ([PR #168](https://github.com/ctdoteam1110/ctdozlite/pull/168), [PR #166](https://github.com/ctdoteam1110/ctdozlite/pull/166) bởi @minhngoc2512):** Lưu dữ liệu nhất quán tại `$XDG_DATA_HOME/ctdozlite` kèm di trú tự động; thêm biểu tượng khay hệ thống (StatusNotifierItem via `ksni`) hiển thị chấm đỏ chưa đọc và đóng xuống khay nền.
  - **Bình chọn nhóm (Group Polls) ([PR #193](https://github.com/ctdoteam1110/ctdozlite/pull/193)):** Hiển thị thẻ bình chọn nhóm trực tiếp và cho phép bầu chọn ngay trong ứng dụng.
  - **Emoji màu Twemoji & Font Open Sans ([PR #189](https://github.com/ctdoteam1110/ctdozlite/pull/189), [PR #180](https://github.com/ctdoteam1110/ctdozlite/pull/180)):** Nhúng gói Twemoji (`twemoji72.pack`), `NotoEmoji` và tùy chọn font `Open Sans`.
  - **Lưu ảnh/video về thư mục Downloads & Trình duyệt ảnh hội thoại ([PR #167](https://github.com/ctdoteam1110/ctdozlite/pull/167), [PR #177](https://github.com/ctdoteam1110/ctdozlite/pull/177)):** Tải trực tiếp ảnh/video vào thư mục `Downloads` hệ điều hành và xem duyệt toàn bộ ảnh trong cuộc trò chuyện qua `ImageViewerModal`.
  - **Dán ảnh `Ctrl+V` (`vendor/egui-winit`, [PR #165](https://github.com/ctdoteam1110/ctdozlite/pull/165))**, **Khử răng cưa avatar tròn & emoticon `/-code` ([PR #169](https://github.com/ctdoteam1110/ctdozlite/pull/169))**, **Menu chuột phải không viền & danh sách hội thoại gọn ([PR #173](https://github.com/ctdoteam1110/ctdozlite/pull/173))**, **Báo trạng thái đồng bộ chưa đầy đủ ([PR #162](https://github.com/ctdoteam1110/ctdozlite/pull/162) bởi @NamGTitm)**, **Gửi ID thật khi thả cảm xúc/trả lời trích dẫn ([PR #171](https://github.com/ctdoteam1110/ctdozlite/pull/171), [PR #190](https://github.com/ctdoteam1110/ctdozlite/pull/190))**, **Phân loại tệp âm thanh theo phần mở rộng ([PR #191](https://github.com/ctdoteam1110/ctdozlite/pull/191))**, **Tô sáng mention chính xác ([PR #161](https://github.com/ctdoteam1110/ctdozlite/pull/161))**, **Giới hạn nội dung popup thông báo ([PR #176](https://github.com/ctdoteam1110/ctdozlite/pull/176))** và **Chặn phát lại banner reaction cũ khi mở app ([PR #154](https://github.com/ctdoteam1110/ctdozlite/pull/154))**.

### Fixed (Sửa lỗi, Tối ưu RAM & CI/CD)
- **Tối ưu RAM, CPU & giảm luồng hệ thống ([#183](https://github.com/ctdoteam1110/ctdozlite/issues/183)):** Bảo vệ các texture đang hiển thị trên khung hình (`ResourceLru::insert_protecting` ngân sách 64 MB kết hợp `FRAME_TOUCHED_TEXTURES`), giới hạn kích thước giải mã ảnh (`target_decode_max_dim`: avatar `128px`, ảnh thường `720px`, HD `2048px`) và số tác vụ tải sticker đồng thời (`Semaphore(4)`), loại bỏ Tokio runtime thừa ở chế độ GUI (giảm ~39% số thread), đồng thời ghi `UNEXPECTED_EXIT` & stacktrace vào `crash.log`.
- **Mở Cài đặt tức thì không khựng (`src/media.rs`, `src/gui/modals.rs`, `src/gui/workspace.rs`):** Dò thiết bị micro/camera chạy nền không chặn UI (`list_media_devices_nonblocking`), loại bỏ thao tác chụp màn hình + làm mờ CPU đồng bộ khi mở Cài đặt, và sửa lỗi không mở được Cài đặt khi đang ở tab Danh bạ.
- **Sửa lỗi người dùng báo cáo & ổn định dữ liệu (`src/account_manager.rs`, `src/chat.rs`, `src/gui/worker.rs`):** Sửa lỗi bật/tắt thông báo hội thoại ([#199](https://github.com/ctdoteam1110/ctdozlite/issues/199)), gửi ảnh trong Mini App ([#196](https://github.com/ctdoteam1110/ctdozlite/issues/196)), thu hồi tin nhắn gửi đi, và cô lập snapshot đa tài khoản theo UIN.
- **Sửa lỗi Windows CI test & tối ưu pipeline CI/CD (`src/data_dir.rs`, `scripts/check_invariants.py`, `.github/workflows/ci-release.yml`):** Xử lý đúng đường dẫn POSIX `/data/xdg` trong unit test `data_dir` trên Windows, bổ sung cổng kiểm tra invariant `scripts/check_invariants.py`, thêm `concurrency` và gác cổng `needs: [prepare, test]` trước các job đóng gói đa nền tảng.

### Vinh danh đóng góp mới trong v0.1.3
- **@minhngoc2512:** Đóng góp loạt PR cải thiện Linux XDG data dir & tray icon (#166, #168), lưu ảnh/video Downloads (#167), trình duyệt ảnh (#177), avatar/emoticon (#169), UI menu/settings (#173), emoji màu (#189), Open Sans (#180), bình chọn nhóm (#193) và nhiều bản vá giao thức/UI khác.
- **@NamGTitm:** [PR #162](https://github.com/ctdoteam1110/ctdozlite/pull/162) (báo trạng thái đồng bộ lịch sử chưa đầy đủ).

## [0.1.2] - 2026-11-16

### Added (Tính năng mới & Cập nhật)
- **Đồng bộ tin nhắn Sync V2 di động tối ưu (`src/chat.rs`, `src/gui/modals.rs`):** Truyền `tempKey` quét mã QR vào gói `cmd 590` và kích hoạt song song phiên HTTP `cmd 12888`; thanh tiến trình đồng bộ hiển thị trực quan phần trăm `%`, trạng thái giải mã gói tin từ điện thoại và văn bản hướng dẫn rõ ràng.
- **Thẻ cuộc gọi chuyên nghiệp (Call Cards) (`src/history.rs`, `src/gui/messages.rs`):** Chuẩn hóa toàn bộ tin nhắn cuộc gọi thoại/video thành thẻ cuộc gọi có icon trực quan, phân biệt chiều cuộc gọi (đến, đi, nhỡ, đã hủy), thời lượng hiển thị chi tiết (ví dụ: `0 phút 20 giây`) và nút "Gọi lại".
- **Căn lề Album ảnh chuẩn xác (`src/gui/messages.rs`):** Khắc phục triệt để lỗi bong bóng lưới album ảnh gửi đi bị lệch giữa, tự động tính toán chính xác bề rộng hiển thị (`album_rendered_width`) và bám sát mép phải (flush right) đồng bộ với giao diện chung.
- **Gửi nhiều tệp và album ảnh dạng lưới ([PR #127](https://github.com/ctdoteam1110/ctdozlite/pull/127) bởi @gr219):** Hỗ trợ đính kèm nhiều tệp/thư mục, gom ảnh gửi đi thành album `groupLayoutId` và hiển thị lưới 2–3 cột gọn gàng trong bong bóng chat.
- **Tải Sync V2 WASM trực tiếp từ Zalo PC app.asar ([PR #145](https://github.com/ctdoteam1110/ctdozlite/pull/145) bởi @gr219):** Tự động phát hiện và trích xuất `libzproto_wasm` từ Zalo PC cài sẵn trên máy mà không cần tải thêm bên ngoài.
- **Console TUI Workspace & LLM Agent Loop ([PR #137](https://github.com/ctdoteam1110/ctdozlite/pull/137), [PR #144](https://github.com/ctdoteam1110/ctdozlite/pull/144) bởi @hoanglong149):** Mở rộng giao diện dòng lệnh TUI, tích hợp nhà cung cấp LLM, vòng lặp Agent tự động, khóa luồng MCP và cổng bảo mật riêng tư.
- **Cầu nối 2 chiều Telegram ↔ Zalo ([PR #143](https://github.com/ctdoteam1110/ctdozlite/pull/143) bởi @hoanglong149):** Hỗ trợ relay tin nhắn văn bản giữa Telegram bot và Zalo hội thoại kèm bộ đệm hạn ngạch LRU và cơ chế chống dội tin (echo-guard).
- **Trình chuyển đổi đa tài khoản nhanh (Multi-Account Switcher) ([PR #142](https://github.com/ctdoteam1110/ctdozlite/pull/142) bởi @ducseul):** Cho phép xem danh sách, chuyển đổi tức thì và quản lý phiên của nhiều tài khoản Zalo lưu trên máy.
- **Thiết kế lại Card tệp đính kèm & Tối ưu phát video ([PR #148](https://github.com/ctdoteam1110/ctdozlite/pull/148) bởi @Fin12n):** Giao diện thẻ tệp hiện đại, xử lý mượt mà luồng phát video và tinh chỉnh trải nghiệm xem trước tệp.
- **Xem trước tài liệu trong ứng dụng (`src/doc_preview.rs`):** Hỗ trợ đọc nhanh nội dung docx, xlsx, pptx, pdf, txt, csv, md ngay trong bong bóng chat.
- **Thư mục dữ liệu chuẩn macOS & Hoàn thiện CI/CD Cross-Platform (`tests/data_directory_cli.rs`, `.github/workflows/ci-release.yml`):** Tuân thủ đường dẫn dữ liệu chuẩn `Application Support/ctdozlite` trên macOS, đảm bảo toàn bộ pipeline build và kiểm thử đa nền tảng (Linux, Windows, macOS) chạy hoàn toàn 100% xanh.

### Fixed (Sửa lỗi & Tối ưu hiệu năng)
- **Sửa lỗi hiển thị chuỗi thời lượng số trần trên tin nhắn cuộc gọi cũ:** Nâng cấp migration cơ sở dữ liệu SQLite cục bộ để chuẩn hóa các tin nhắn lưu dạng chuỗi thô (`0:18`, `0:28`, ...) về định dạng tin nhắn cuộc gọi chuẩn kèm metadata.
- **Giảm tải CPU 100% khi chạy nền ([PR #136](https://github.com/ctdoteam1110/ctdozlite/pull/136) bởi @hoanglong149):** Khống chế chu kỳ vẽ lại poll-driven layout, lưu bộ đệm lọc/sắp xếp danh sách sidebar giúp ứng dụng hoạt động êm ái, tiết kiệm pin.
- **Bảo toàn URL khi chuyển tiếp liên kết Rich Link ([PR #134](https://github.com/ctdoteam1110/ctdozlite/pull/134) bởi @cuongdm75):** Đảm bảo giữ nguyên fallback văn bản chứa liên kết gốc khi chuyển tiếp tin nhắn preview sang người nhận khác.
- **Cải tiến dán nhiều tệp từ clipboard:** Dán cộng dồn tệp vào hàng chờ thay vì ghi đè, hỗ trợ trọn vẹn danh sách tệp từ File Explorer, macOS Finder và Linux file manager.

### Vinh danh đóng góp từ Cộng đồng & Tác giả (Authors & Contributors)
- **Đồng tác giả (Authors):** TIPC1110 (`tienichpc1110@gmail.com`) & Đỗ Thành ([@thanhdo1110](https://github.com/thanhdo1110)).
- **Cộng đồng đóng góp PRs xuất sắc cho v0.1.2:**
  - **@hoanglong149:** [PR #136](https://github.com/ctdoteam1110/ctdozlite/pull/136) (tối ưu CPU idle), [PR #137](https://github.com/ctdoteam1110/ctdozlite/pull/137) & [PR #144](https://github.com/ctdoteam1110/ctdozlite/pull/144) (Console TUI + LLM Agent Workspace), [PR #143](https://github.com/ctdoteam1110/ctdozlite/pull/143) (Telegram ↔ Zalo bridge).
  - **@gr219:** [PR #127](https://github.com/ctdoteam1110/ctdozlite/pull/127) (Đính kèm nhiều tệp & Album ảnh dạng lưới), [PR #145](https://github.com/ctdoteam1110/ctdozlite/pull/145) (Trích xuất Sync v2 WASM từ Zalo app.asar).
  - **@Fin12n:** [PR #148](https://github.com/ctdoteam1110/ctdozlite/pull/148) (Redesign file card UI, video playback & sync polish).
  - **@ducseul:** [PR #142](https://github.com/ctdoteam1110/ctdozlite/pull/142) (Multi-account switcher UI & account management).
  - **@cuongdm75:** [PR #134](https://github.com/ctdoteam1110/ctdozlite/pull/134) (Preserve URL on rich link forward fallback).
  - **@nguyenhoclaptrinh, @ziq3, @Leoaxo098:** Nghiên cứu và đề xuất vá lỗi Sync V2 mobile handshake, Windows console flash và reaction banner replay.

## [0.1.0] - 2026-11-09

### Added (Tính năng mới & Cập nhật)
- **Đồng bộ tin nhắn Sync v2 di động bằng Wasmtime (`src/zproto_host.rs`, `src/history_sync.rs`):** Nhúng trực tiếp engine WASM `libzproto_wasm` của Zalo PC thông qua runtime Wasmtime thuần Rust, loại bỏ hoàn toàn việc phụ thuộc vào Node.js bên ngoài khi thực hiện đồng bộ tin nhắn từ thiết bị di động (hỗ trợ bắt tay Curve25519/X25519, giải mã session key và streaming gói tin).
- **Giao thức ghim và bỏ ghim tin nhắn qua API máy chủ (`src/chat.rs`, `src/endpoints.rs`):** Tích hợp reverse-engineering các endpoint bảng tin Zalo (`friendboard-wpa` cho chat 1-1 và `groupboard-wpa` cho nhóm), cấu trúc hóa dữ liệu `MSG_TOPIC` với đầy đủ định danh tin nhắn (`global_msg_id`, `client_msg_id`).
- **Ghi nhận đóng góp từ cộng đồng:** Bổ sung các đóng góp tiêu biểu từ @gr219 (xử lý `file_done`, spawn helper ETXTBSY), @Leoaxo098 (khóa composer nhóm bị giới hạn), và @hoanglong149 (nghiên cứu WASM Sync v2) vào danh sách vinh danh và cập nhật quy mô codebase lên hơn 73.300+ dòng.

### Fixed (Sửa lỗi & Tinh chỉnh giao diện)
- **Sửa lỗi gửi lại thông báo và đếm lại tin nhắn chưa đọc khi mở lại ứng dụng ([#122](https://github.com/ctdoteam1110/ctdozlite/issues/122)):** Khi khởi động ứng dụng, nạp trực tiếp điểm đọc từ đúng cơ sở dữ liệu tài khoản (`accounts/<uin>_history.db`) thay vì file mặc định. Bổ sung bộ lọc so sánh `last_seen_id` khi đồng bộ nền để không bao giờ đếm lại các tin nhắn đã đọc thành tin chưa đọc.
- **Tối ưu hóa layout Responsive & ngăn vỡ khung chat trên màn hình nhỏ ([#123](https://github.com/ctdoteam1110/ctdozlite/issues/123)):** Khôi phục các điểm ngắt responsive (`is_compact_w`, `is_narrow_w`), tự động ẩn thanh thông tin drawer bên phải khi cửa sổ quá hẹp. Cho phép co giãn sidebar hội thoại linh hoạt theo tỷ lệ (tối đa 42% chiều rộng màn hình). Thêm cơ chế `.truncate()` ở tiêu đề chat để ngăn tràn chữ đè lên cụm nút gọi điện/video.
- **Ẩn các liên hệ chưa có tin nhắn trong danh sách chat chính:** Chỉ hiển thị những người dùng đã có phát sinh tin nhắn qua lại trong danh sách hội thoại bên trái (chuẩn hành vi Zalo gốc), ẩn các tài khoản danh bạ trống giúp sidebar gọn gàng hơn.
- **Sửa lỗi ký tự ô vuông (Tofu) và thiết kế lại popup thông báo:** Thay thế toàn bộ ký tự Unicode checkmark `✓` và dấu đóng `✕` không được font hỗ trợ bằng icon vector Lucide (`lucide::CHECK`, `lucide::X`). Mở rộng kích thước, padding và chiều cao thanh nhập liệu trong popup thông báo nổi góc màn hình.
- **Hợp nhất cảm xúc tin nhắn (Reaction):** Gộp các phản ứng cùng loại emoji thành một biểu tượng duy nhất kèm số lượng tổng, bổ sung hộp thoại chi tiết xem danh sách người thả cảm xúc.

## [0.0.9] - 2026-11-08

### Added (Tính năng mới & Cập nhật)
- **Họp nhóm Zavi trực tiếp (`src/call.rs`, `src/gui/workspace.rs`):** Tích hợp nút gọi nhóm "Họp Zavi" trên header thanh công cụ nhóm, hỗ trợ báo hiệu và kết nối luồng hội nghị đa điểm Zavi.
- **Popup thông báo nổi góc màn hình (Corner Notification) & Âm thanh báo (`src/gui/modals.rs`, `src/media.rs`):** Hiển thị thẻ thông báo tin nhắn mới ngoài desktop kèm nút mở chat nhanh, trả lời trực tiếp từ thông báo và phát âm thanh chuông báo tin nhắn (`play_notification_chime`).
- **Nút cuộn nhanh xuống tin nhắn mới nhất (`src/gui/workspace.rs`):** Tự động hiển thị nút mũi tên trôi ở góc dưới bên phải khung chat khi cuộn lên xem tin nhắn cũ, bấm để nhảy tức thì về tin nhắn mới nhất và triệt tiêu hiện tượng giật hình (flicker).
- **Hỗ trợ ghim tin nhắn cá nhân và đánh dấu sao cục bộ:** Bổ sung trường `is_pinned`, `is_starred` trong bong bóng tin nhắn và thanh thông báo tin ghim ở đầu cuộc trò chuyện.

### Fixed (Sửa lỗi)
- **Sửa lỗi đơ cuộc gọi video (Video call freeze):** Tinh chỉnh tiến trình bắt tay ZRTP và bộ đệm RTP/RTCP của luồng webcam/video, tự động đóng màn hình gọi khi đối phương đã nghe máy ở thiết bị khác.
- **Bảo mật & Tránh lộ tên file tạm:** Sửa lỗi đặt tên ảnh dán từ clipboard (`clip_preview_*`), ngăn ngừa rủi ro SSRF và loại trừ tệp lưu khóa riêng tư `sync_v2_keys.json` khỏi kho Git.
- **Tập tin đính kèm bất đồng bộ ([#85](https://github.com/ctdoteam1110/ctdozlite/issues/85)):** Đợi tín hiệu `file_done` trước khi hoàn tất gửi tệp đính kèm lớn, khắc phục lỗi HTTP 405 trên nút kẹp giấy.

## [0.0.8] - 2026-11-04

### Added (Tính năng mới & Cập nhật)
- **Hoàn thiện đồng bộ dữ liệu di động Android (`src/history_sync.rs`):** Hỗ trợ giải nén và giải mã toàn diện các tệp container `.db.crypt` (RSA 2048 + AES-256-CBC + LZMA2) từ bản sao lưu Zalo Android.
- **Nghiên cứu & Bắt tay Sync v2 iOS (Curve25519 / X25519 Double-Ratchet):** Triển khai giao thức bắt tay trao đổi khóa phiên cho việc đồng bộ từ thiết bị Apple iOS.
- **Quản lý đa tài khoản (Multi-Profile) (`src/account_manager.rs`):** Cho phép lưu trữ và chuyển đổi nhanh giữa nhiều tài khoản Zalo trên cùng một máy, lưu cơ sở dữ liệu tách biệt theo định danh (`accounts/<uin>_history.db`).
- **Xem Nhật ký mạng xã hội Zalo (`src/feed.rs`, `src/bin/view_feed.rs`):** Hỗ trợ nạp và đọc bảng tin nhật ký bạn bè từ cache SQLite cục bộ.

### Fixed (Sửa lỗi)
- **Khóa ô nhập liệu khi bị chặn chat trong nhóm ([#97](https://github.com/ctdoteam1110/ctdozlite/issues/97)):** Nhận diện cờ `posting_restricted` từ cấu hình nhóm Zalo và vô hiệu hóa thanh soạn thảo đối với thành viên không có quyền nhắn tin.
- **Tối ưu hóa khởi động với lịch sử chat lớn ([#44](https://github.com/ctdoteam1110/ctdozlite/issues/44)):** Tăng tốc mở ứng dụng bằng cơ chế nạp lịch sử phân trang `PRELOAD_MSGS` thay vì nạp toàn bộ tin nhắn vào RAM.

## [0.0.7] - 2026-11-03

### Fixed (Sửa lỗi & Tinh chỉnh giao diện)
- **Sửa lỗi gõ tiếng Việt Telex trên macOS bị nuốt dấu cách & lỗi phím Enter ([#71](https://github.com/ctdoteam1110/ctdozlite/issues/71)):** Bảo toàn ký tự khoảng trắng (`" "`) trong sự kiện `Event::Ime(ImeEvent::Commit(" "))` của macOS NSTextInputClient/egui trước đây bị lọc nhầm bởi `.is_empty()`, đồng thời gắn cờ `ime_Preedit_active` để phím `Enter` chỉ xác nhận từ đang gõ dấu thay vì gửi tin nhắn sớm.
- **Hiển thị trực tiếp ảnh trong hội thoại & Trình xem ảnh tích hợp ([#72](https://github.com/ctdoteam1110/ctdozlite/issues/72)):** Phóng to khung hiển thị ảnh trực tiếp trong bong bóng chat lên tối đa `340x320`, tự động ẩn chuỗi URL CDN thô (`https://...zdn.vn/...`) khi đã có ảnh đính kèm, và chuyển toàn bộ thao tác bấm vào ảnh hoặc liên kết ảnh sang mở `ImageViewerModal` ngay trong ứng dụng (hỗ trợ phóng to/thu nhỏ, sao chép ảnh vào clipboard và lưu về máy).
- **Tự động kích hoạt đồng bộ tin nhắn từ điện thoại ngay khi đăng nhập ([#73](https://github.com/ctdoteam1110/ctdozlite/issues/73)):** Tự động khởi chạy đồng bộ lịch sử đám mây kèm gửi gói yêu cầu WebSocket `cmd 12000` & `cmd 12888` tới điện thoại ngay sau khi đăng nhập QR/Mật khẩu hoặc khôi phục phiên mà không cần bấm nút thủ công.
- **Tải tệp đính kèm trực tiếp & giữ nguyên tên file gốc của người gửi ([#74](https://github.com/ctdoteam1110/ctdozlite/issues/74)):** Sửa thứ tự trích xuất tên tệp trong `parse_chat_message` (`src/chat.rs`) ưu tiên trường `title` trước `href` để không bao giờ lấy nhầm đường dẫn endpoint `renewMedia.doc` của Zalo CDN, đồng thời tải trực tiếp tệp về thư mục `Downloads` với đúng tên gốc của người gửi thay vì mở trình duyệt ngoài.

## [0.0.6] - 2026-11-02

### Added (Tính năng mới & Cập nhật)
- **Trang Danh bạ chuẩn Zalo PC (`src/gui/modals.rs`, `src/gui/workspace.rs`):** Hợp nhất hai nút Cá nhân và Nhóm chat trên thanh điều hướng trái thành mục **Danh bạ** duy nhất với 4 phân mục chuẩn Zalo Desktop (*Danh sách bạn bè*, *Danh sách nhóm và cộng đồng*, *Lời mời kết bạn*, *Lời mời vào nhóm và cộng đồng*), hỗ trợ gom nhóm theo chữ cái đầu (`A–Z`), tìm kiếm và lọc nhanh.
- **Khôi phục gói nhãn dán động "Mèo Ami Bụng Bự (GIF)" (`src/gui/stickers.rs`, `src/assets/ami_fat_cat/`):** Tích hợp bộ 15 sticker GIF động trong bảng chọn nhãn dán và hỗ trợ gửi/hiển thị trực tiếp dưới dạng ảnh động mượt mà.
- **Hiển thị văn bản định dạng giàu (Markdown & Zalo RTF `textProperties`) (`src/chat.rs`, `src/gui/messages.rs`):** Giải mã định dạng `styles` trong `params.textProperties` của Zalo PC/Mobile và hỗ trợ hiển thị trực tiếp **in đậm**, *in nghiêng*, ~~gạch ngang~~, `inline code`, khối mã (`code block`), trích dẫn (`blockquote`), tiêu đề và danh sách ngay trong bong bóng tin nhắn.
- **Đồng bộ trạng thái tắt thông báo (Mute) hai chiều ([#67](https://github.com/ctdoteam1110/ctdozlite/issues/67)), Đồng bộ tin nhắn từ điện thoại ([#68](https://github.com/ctdoteam1110/ctdozlite/issues/68)) & Hỗ trợ Đa tài khoản / Proxy ([#64](https://github.com/ctdoteam1110/ctdozlite/issues/64)).**

### Fixed (Sửa lỗi & Tinh chỉnh giao diện)
- **Cải tiến khung nhập tin nhắn đa dòng (`src/gui/workspace.rs`):** Tự động mở rộng chiều cao từ 1 lên tối đa 5 dòng (`34px` → `114px`) khi nhấn `Shift + Enter`, từ dòng thứ 6 trở đi tự cuộn dọc bên trong và khóa cứng chiều ngang để không bao giờ đẩy lệch cụm nút `🕒` và `Gửi`.
- **Thiết kế lại hộp thoại Hẹn giờ gửi tin nhắn & Nhắc hẹn (`src/gui/modals.rs`):** Chuyển sang thẻ nổi bo góc hiện đại có màn mờ nền (`backdrop`), lưới 4 nút chọn nhanh cân đối và băng thông báo vàng hổ phách độ tương phản cao.

## [0.0.5] - 2026-11-02

### Fixed (Sửa lỗi)
- **Sửa triệt để lỗi gộp nhầm/nhảy sai hội thoại khi tên Zalo trùng nhau ([#63](https://github.com/ctdoteam1110/ctdozlite/issues/63)):** Tách biệt hoàn toàn định danh theo `thread_id` thực tế trong `threads_represent_same_contact` (`src/chat.rs`), khôi phục lựa chọn hội thoại theo `t.id == prev.id` (`src/gui.rs`), giới hạn ánh xạ tên trong SQLite `hydrate_threads` (`src/store.rs`) chỉ cho `"Cloud của tôi"`, và ưu tiên `partner_id` khi tra cứu avatar cuộc gọi.
- **Sửa lỗi khởi tạo & kiểm tra gói cài đặt macOS native helpers ([#58](https://github.com/ctdoteam1110/ctdozlite/issues/58), [#20](https://github.com/ctdoteam1110/ctdozlite/issues/20)):** Xác thực kiến trúc `arm64`/`x86_64`/Universal và chữ ký ad-hoc cho `ctdozlite.app` trước khi đóng gói `.dmg`.
- **Mạng & Failover đa máy chủ tự động ([#27](https://github.com/ctdoteam1110/ctdozlite/issues/27)):** Tự động chuyển tiếp qua danh sách máy chủ dự phòng cho từng dịch vụ (`friend`, `group`, `group_poll`, `chat`, `msg`, `conversation`, `profile`) khi gặp lỗi kết nối hoặc HTTP 404/5xx.
- **Làm mới hội thoại minh bạch ([#23](https://github.com/ctdoteam1110/ctdozlite/issues/23)):** Đổi nhãn nút "Đã đồng bộ đám mây" trong hồ sơ thành "Làm mới hội thoại" và hiển thị chính xác số hội thoại/tin nhắn mới hoặc thông báo lỗi mạng thực tế.

### Added (Tính năng mới & Cập nhật)
- **Tự động kiểm tra, thông báo & cập nhật trực tiếp qua GitHub Releases API:** Tự động truy vấn `https://api.github.com/repos/ctdoteam1110/ctdozlite/releases/latest` khi khởi động và định kỳ mỗi 30 phút, gửi thông báo hệ điều hành (macOS Notification Center / Linux `notify-send` / Windows PowerShell toast), hiển thị thanh thông báo nổi và hộp thoại chi tiết danh sách sửa lỗi/cập nhật kèm nút **Cập nhật tự động ngay** (xác thực `SHA256SUMS.txt` + chữ ký số).
- **Hẹn giờ gửi tin nhắn & Nhắc hẹn ([#38](https://github.com/ctdoteam1110/ctdozlite/issues/38), [#24](https://github.com/ctdoteam1110/ctdozlite/issues/24)):** Bổ sung bảng `scheduled_messages` trong SQLite, bộ điều phối nền kiểm tra mỗi 2 giây trong worker, nút `🕒` cạnh ô nhập tin nhắn và hộp thoại quản lý tin nhắn hẹn giờ (`+15m`, `+1h`, `18:00 hôm nay`, `08:00 ngày mai` hoặc `YYYY-MM-DD HH:MM`).
- **REST API, MCP Server & Auto-Reply ([#35](https://github.com/ctdoteam1110/ctdozlite/issues/35)):**
  - Máy chủ MCP chuẩn JSON-RPC 2.0 qua `--mcp` (stdio) và `POST /api/v1/mcp` (`list_threads`, `get_messages`, `search_messages`, `send_message`, `schedule_message`, `list_scheduled`, `cancel_scheduled`, `list_autoreply_rules`).
  - Máy chủ HTTP REST API cục bộ (`127.0.0.1`) qua `--api-port <PORT>` hoặc `CTDOZLITE_API_PORT`.
  - Bộ quy tắc tự động trả lời (`autoreply_rules.json`) quản lý trực tiếp trong **Cài đặt → Tiện ích**.
- **Nhập (Migrate) lịch sử tin nhắn từ thư mục/máy khác ([#9](https://github.com/ctdoteam1110/ctdozlite/issues/9)):** Hỗ trợ gộp dữ liệu lịch sử từ file `.db`/`.sqlite`, `.json`/`.jsonl` hoặc toàn bộ thư mục vào `zalo_history.db` một cách idempotent.
- **Tùy biến Theme & Sticker Pack bằng JSON ([#7](https://github.com/ctdoteam1110/ctdozlite/issues/7)):** Hỗ trợ xuất/nạp bảng màu `theme.json` và bộ nhãn dán `custom_stickers.json` ngay trong **Cài đặt → Giao diện**.
- **Menu chuột phải quản lý hội thoại ([#5](https://github.com/ctdoteam1110/ctdozlite/issues/5), [#24](https://github.com/ctdoteam1110/ctdozlite/issues/24)):** Hỗ trợ Ghim/Bỏ ghim, Tắt/Bật thông báo, Ẩn/Hiện hội thoại, Hẹn giờ gửi tin nhắn và Xoá lịch sử cuộc trò chuyện.
- **Đóng gói cục bộ ([#15](https://github.com/ctdoteam1110/ctdozlite/issues/15)), Phân loại Release Notes ([#14](https://github.com/ctdoteam1110/ctdozlite/issues/14)) & Tối ưu CI ([#17](https://github.com/ctdoteam1110/ctdozlite/issues/17), [#13](https://github.com/ctdoteam1110/ctdozlite/issues/13), [#12](https://github.com/ctdoteam1110/ctdozlite/issues/12), [#10](https://github.com/ctdoteam1110/ctdozlite/issues/10)):** Thêm `packaging/package-local.sh`, `packaging/package-local.ps1`, `.github/release.yml`, manifest `latest.json` kèm SHA-256 và bộ test giao thức giải mã (`#19`, `#16`).

## [0.0.3] - 2026-04-19

### Added
- Đồng bộ lịch sử phân trang có lưu trạng thái (`src/history_sync.rs`) và giải mã gói sao lưu lịch sử Zalo PC (`src/history_backup.rs`).
- Trình tự cập nhật an toàn có kiểm tra mã băm SHA-256 và chữ ký tệp thực thi (`src/updater.rs`).
- Hỗ trợ tùy chọn `--data-dir` và biến môi trường `CTDOZLITE_DATA_DIR` (`src/paths.rs`).
