# Hướng dẫn sử dụng i-alo

Tài liệu tóm tắt các tùy chọn dòng lệnh, thao tác trên giao diện đồ họa (GUI) và bảng phím tắt của giao diện terminal (TUI).

---

## 1. Tham số dòng lệnh (CLI Flags)

| Tham số | Ý nghĩa | Ví dụ |
|---|---|---|
| `--data-dir <PATH>` | Chọn thư mục lưu phiên, cache, log và cơ sở dữ liệu; đường dẫn tương đối tính từ thư mục khởi chạy. | `i-alo --data-dir ./local-data --gui` |
| `--profile <TÊN>` | Chạy hồ sơ dữ liệu riêng trong thư mục con `profiles/<tên>`. | `i-alo --profile work --gui` |
| `--print-data-dir` | Chuẩn bị và in thư mục dữ liệu rồi thoát, không mở giao diện hay kết nối mạng. | `i-alo --print-data-dir` |
| `--gui` | Chạy chế độ giao diện đồ họa (mặc định nếu không truyền tham số). | `i-alo --gui` |
| `--tui` | Chạy chế độ giao diện dòng lệnh trong terminal. | `i-alo --tui` |
| `--qr` | Yêu cầu tạo mã QR đăng nhập ngay khi khởi động TUI. | `i-alo --tui --qr` |
| `--dev` | Bật thanh công cụ Dev Inspector để xem log mạng và payload giải mã. | `i-alo --gui --dev` |
| `--api-port <PORT>` | Mở Local HTTP REST API trên `127.0.0.1:<PORT>` (hoặc biến môi trường `I_ALO_API_PORT`). | `i-alo --gui --api-port 8765` |
| `--mcp` | Chạy máy chủ Model Context Protocol (JSON-RPC 2.0 trên stdio). | `i-alo --mcp` |
| `--logout` | Xóa phiên đăng nhập hiện tại (`session.json`) rồi thoát. | `i-alo --logout` |
| `--phone <SỐ>` | Điền sẵn số điện thoại khi thử đăng nhập bằng mật khẩu. | `i-alo --tui --phone 0912345678` |
| `--pass <MK>` | Điền sẵn mật khẩu. | `i-alo --tui --phone 0912345678 --pass ...` |
| `--dump` | Lưu các gói phản hồi JSON ra thư mục `dump/` để phục vụ phân tích. | `i-alo --dump` |
| `--version` / `-V` | In phiên bản rồi thoát mà không khởi tạo thư mục dữ liệu. | `i-alo --version` |

---

Thư mục dữ liệu mặc định (phiên đăng nhập, lịch sử tin nhắn, cache, cài đặt) không phụ thuộc vào thư mục khởi chạy:

| Hệ điều hành | Thư mục mặc định |
| :--- | :--- |
| macOS | `~/Library/Application Support/i-alo` |
| Linux | `$XDG_DATA_HOME/i-alo`, nếu không đặt thì `~/.local/share/i-alo` |
| Windows | Thư mục làm việc hiện tại (như cũ) |

Vì vậy mở app từ menu ứng dụng hay từ terminal ở bất kỳ thư mục nào đều dùng chung một bộ dữ liệu. `--profile <tên>` dùng thư mục con `profiles/<tên>`. `--data-dir` ghi đè mọi lựa chọn trên. Thư mục mặc định trên macOS/Linux và thư mục chỉ định bằng `--data-dir` có quyền `0700` trên Unix. Nếu thư mục không ghi được, chương trình báo lỗi trước khi mở dữ liệu.

**Chuyển dữ liệu cũ trên Linux:** trước đây bản Linux lưu dữ liệu vào thư mục làm việc (thường là `~` khi mở từ menu). Lần đầu chạy bản mới, nếu thư mục mặc định còn trống, chương trình tự **sao chép** dữ liệu cũ từ thư mục làm việc hoặc `~` (chọn nơi dùng gần nhất) sang thư mục mới. Chỉ các tệp dữ liệu của app được sao chép (`session*.json`, `zalo_history.db`, `accounts/`, `app_settings.json`, `stickers_cache/`, …); log và tệp khác không bị đụng tới. Bản gốc được giữ nguyên, có thể tự xóa sau khi kiểm tra. Không sao chép khi đã dùng `--data-dir`.

`--version` không chuẩn bị thư mục dữ liệu. Có thể dùng `--data-dir` để chọn lại thư mục đã có dữ liệu.

## 2. Giao diện đồ họa (GUI)

### 2.1. Đăng nhập
1. Chạy `./target/release/i-alo --gui`.
2. Mở ứng dụng Zalo trên điện thoại, quét mã QR hiển thị trên màn hình và bấm **Đăng nhập**.
3. Sau khi xác nhận, phiên làm việc được lưu vào `session.json`. Ở những lần mở tiếp theo, ứng dụng tự nạp lại phiên này mà không cần quét lại mã QR.

### 2.2. Nhắn tin & Gợi ý Sticker tự động
- **Tìm kiếm và lọc hội thoại:** Sử dụng ô tìm kiếm phía trên danh sách bên trái (hỗ trợ tìm tiếng Việt không dấu) hoặc lọc theo các tab *Tất cả*, *Cá nhân*, *Nhóm*.
- **Gợi ý nhãn dán khi đang gõ:**
  - Khi nhập từ khóa hoặc cụm từ ngắn trong ô chat (`xin chào`, `cảm ơn`, `ok`, `haha`, `buồn`, `khóc`, `nhớ`, `cố lên`, `mệt quá`, `đi chơi`, `trà sữa`...), ứng dụng tự động truy vấn API sticker của Zalo và hiển thị dải gợi ý phía trên khung soạn thảo.
  - Bấm trực tiếp vào sticker để gửi, hoặc dùng phím mũi tên `↑` để chọn lên thanh gợi ý, `←` / `→` để di chuyển, `Enter` để gửi và `Esc` để đóng.
  - Bấm biểu tượng kính lúp ở góc phải thanh gợi ý để mở toàn bộ kết quả tìm kiếm của từ khóa đó trong bảng Sticker Picker.
- **Kho nhãn dán (Sticker Picker):**
  - Bấm biểu tượng nhãn dán cạnh ô nhập tin nhắn để mở bảng chọn.
  - Tab **Tìm kiếm** tự động tìm nhãn dán ngay khi gõ từ khóa mà không cần bấm Enter.
  - Tab **Kho nhãn** cho phép duyệt và ghim các bộ nhãn dán từ máy chủ Zalo.
- **Tương tác trên tin nhắn:**
  - Rê chuột lên bong bóng tin nhắn để dùng nhanh nút **Thả tim (`❤️`)**, **Trả lời**, **Chuyển tiếp** hoặc mở menu mở rộng (`...`).
  - Nhấp chuột phải vào bong bóng tin nhắn để chọn đầy đủ cảm xúc (reaction), trả lời trích dẫn, chuyển tiếp, sao chép nội dung, ghim, đánh dấu sao, thu hồi tin nhắn với mọi người hoặc xóa ở phía cá nhân.
  - Hỗ trợ dán ảnh trực tiếp từ clipboard (`Ctrl+V` / `Cmd+V`), xem trước tài liệu (PDF/DOCX/XLSX/PPTX/CSV), bình chọn nhóm (Group Polls) và mở trình duyệt ảnh toàn hội thoại (`ImageViewerModal`).

### 2.3. Bảo mật PIN 4 số, Đa tài khoản, Khay hệ thống & Bộ nhớ
- **Khóa ứng dụng (App Lock PIN4):** Bật trong **Cài đặt → Quyền riêng tư** (hoặc modal thiết lập nhanh), hỗ trợ khóa tức thì bằng phím tắt `Ctrl+L` / nút ổ khóa trên thanh tiêu đề, tự động khóa khi không tương tác hoặc ngủ máy, ẩn nội dung thông báo và cách ly cuộc gọi khi đang khóa.
- **Quản lý bộ nhớ 3 tầng (Storage Manager):** Mở trong **Cài đặt → Lưu trữ** để xem dung lượng dữ liệu gốc, media, cache, dọn dẹp hoặc di chuyển thư mục lưu trữ.
- **Đa tài khoản (Multi-Account Switcher):** Quản lý và chuyển đổi tức thì giữa các tài khoản đã đăng nhập mà không lẫn DB/cache.
- **Thu gọn xuống khay hệ thống (Close-to-Tray):** Bật trong Cài đặt trên Windows (`#213`) hoặc Linux X11 (`#166`).

### 2.4. Gọi thoại và gọi video 1-1
- Trong cuộc trò chuyện cá nhân, bấm biểu tượng điện thoại hoặc máy quay ở góc phải thanh tiêu đề hội thoại để bắt đầu cuộc gọi.
- Thiết bị thu âm (Mic) và máy ảnh (Camera) có thể chọn trực tiếp trong cửa sổ cuộc gọi hoặc tại mục **Cài đặt -> Cài đặt chung**.

### 2.5. Trợ lý AI (DeepSeek qua gói OpenCode Go)
1. Vào **Cài đặt → Tiện ích → Trợ lý AI (LLM)**, bấm **Dùng DeepSeek qua gói OpenCode Go**. App điền sẵn Base URL `https://opencode.ai/inference/go/openai/v1` và model `deepseek-v4.1-flash`.
2. Lấy API key ở [OpenCode Console](https://opencode.ai/console) (tài khoản có gói Go), dán vào ô **API key** rồi bấm **Lưu key**. Key được lưu trong kho khoá của hệ điều hành (Windows Credential Manager), không nằm trong `app_settings.json`.
3. Bấm **Kiểm tra kết nối**. App gửi một yêu cầu rất nhỏ rồi báo host, model và độ trễ.

Nếu `app_settings.json` còn key từ bản cũ, lần mở app đầu tiên sẽ tự chuyển key đó sang kho khoá. Nên đổi key sau khi chuyển, vì các bản sao cũ của tệp cấu hình vẫn còn key dạng chữ thường. Biến môi trường `CTDOZ_API_KEY` vẫn được ưu tiên hơn key trong kho khoá. Thiết kế: [ADR 0006](adr/0006-os-credential-storage.md).

### 2.6. AI tách công việc từ hội thoại
1. Trong **Cài đặt → Tiện ích → Trợ lý AI (LLM)**, bật **AI tách công việc**. Có thể bật thêm **Tự gắn nhãn phân loại**.
   - **Giới hạn chi phí:** đặt **Tối đa lượt gọi AI mỗi giờ** (mặc định 30) và **Trần token mỗi ngày** (mặc định 2.000 nghìn token; 0 là không giới hạn). Chạm một trong hai giới hạn thì AI ngừng gọi cho tới giờ sau hoặc ngày hôm sau.
   - **Nhật ký AI:** ngay bên dưới là số token đã dùng hôm nay, số lượt gọi trong giờ này và danh sách 100 lần chạy gần nhất (thời điểm, hội thoại, kết quả, số tin đã đọc, số token, model). Dòng lỗi có màu đỏ.
2. Chuột phải một hội thoại → **Bật AI tách công việc**. Hộp thoại sẽ ghi rõ nội dung được gửi tới đâu. Có thể chọn phân tích ngay 30 tin gần nhất.
3. Mở tab **Công việc** (biểu tượng ✓✓ trên thanh bên trái). Tab có hai phần, giống tab Tin nhắn:
   - **Thanh bên trái:** các nhóm việc kèm số liệu (cần làm, đang làm, quá hạn).
     - **Tất cả** và **@ Nhắc tên tôi** (việc từ tin có nhắc @tên bạn hoặc @All).
     - **Khách hàng / hội thoại:** mỗi tag khách hàng là một dòng; hội thoại chưa gắn tag tự là một dòng riêng.
     - **Hội thoại AI đang đọc:** nút **Thao tác** có Chạy ngay, Tóm tắt bằng AI, Gắn tag khách hàng, Tắt AI.
   - **Bảng Kanban bên phải:** bốn cột **Cần làm → Đang làm → Xong → Bỏ qua**.
     - Kéo thẻ sang cột khác để đổi trạng thái, hoặc dùng nút trên thẻ (Bắt đầu, Xong, Về Cần làm, Mở lại).
     - Nút **Khác** để đặt hạn, bỏ hạn, bỏ qua việc. **Đến tin gốc** mở đúng tin nhắn.
     - Lọc theo hạn: Mọi hạn, Quá hạn, Hôm nay. Thẻ quá hạn có viền đỏ.
     - Cột **Bỏ qua** thu gọn sẵn. Bấm **Mở** để xem lại việc đã bỏ qua, **Mở lại** để đưa việc về Cần làm.
   - **Gom việc theo khách hàng:** một khách có nhiều nhóm Zalo thì gắn cùng một tag cho các nhóm đó.
     - Cách gắn: chuột phải hội thoại → **Gắn tag khách hàng…**, hoặc **Thao tác → Gắn tag khách hàng…** trong tab Công việc.
     - Trong hộp gắn tag: `Enter` để lưu, `Esc` để huỷ, hoặc bấm một tag đã có để chọn lại.
     - Việc đã có và việc mới của các nhóm cùng tag tự gom về một dòng. Đổi hoặc bỏ tag thì việc đi theo.
4. **Tóm tắt bằng AI:** bấm **✨ Tóm tắt bằng AI** trong ngăn thông tin nhóm, hoặc chuột phải hội thoại → **Tóm tắt bằng AI**, hoặc nút **Tóm tắt** ở mục Công việc.
   - AI đọc tối đa 80 tin gần nhất (≤12.000 ký tự) và tóm theo các mục: Chủ đề chính, Đã thống nhất, Việc cần làm, Câu hỏi còn mở.
   - Hội thoại chưa bật AI sẽ hiện hộp thoại đồng ý trước; đồng ý xong app tóm tắt luôn.
   - Trong cửa sổ kết quả có **Sao chép**, **Tóm tắt lại**, và với nhóm thì **Lưu vào ghi chú nhóm** (thêm xuống cuối ghi chú, kèm ngày giờ).
   - Mỗi lần tóm tắt tính một lượt trong giới hạn lượt gọi mỗi giờ và tính token vào trần mỗi ngày.

AI chỉ đọc văn bản và tên người gửi của những hội thoại bạn đã bật; không đọc ảnh, tệp hay số điện thoại. Ứng dụng không bao giờ tự gửi tin nhắn. Tắt AI cho một hội thoại vẫn giữ lại các việc đã tìm được. Thiết kế: [ADR 0007](adr/0007-ai-tasks-from-conversations.md).

### 2.7. Lưu trữ đám mây (IDrive e2)
1. Trong IDrive e2: tạo một bucket ở chế độ **riêng tư** và một access key có quyền với bucket đó.
2. Vào **Cài đặt → Lưu trữ đám mây** rồi điền:
   - **Endpoint** (ví dụ `https://s3.us-west-1.idrivee2.com`);
   - **Region**, **Bucket**, **Access key ID**;
   - **Secret access key**: lưu vào Windows Credential Manager, không nằm trong tệp cấu hình.
3. Bấm **Lưu**, rồi bấm **Kiểm tra kết nối**. Phải thấy đủ 5 dấu ✅: kết nối, ghi thử, đọc lại, bucket riêng tư, xoá tệp thử. Nếu bước "Bucket riêng tư" báo lỗi, hãy tắt quyền đọc công khai của bucket.

**Chép tệp lên e2:** trong cùng tab, bật **Tự chép tệp đính kèm lên e2** và chọn loại tệp (Ảnh, Ghi âm, Tài liệu, Video).
- Có thể bật **Chép cả tệp của tin nhắn cũ** và đặt giới hạn dung lượng mỗi tệp.
- App chép trong nền khoảng mỗi 45 giây, tin mới nhất trước, để kịp trước khi link Zalo hết hạn. Tệp trùng nội dung chỉ lưu một lần.
- Khi link Zalo đã hết hạn, ảnh, video, ghi âm và tệp sẽ tự lấy từ e2.
- Bảng số liệu cho biết số tệp đã chép, đang chờ, đã mất trên Zalo (link hết hạn trước khi kịp chép) và bị lỗi. Nút **Thử lại mục lỗi** đưa các mục lỗi vào hàng chờ lại.
- Chỉ máy giữ phiên Zalo mới chép; máy client của chế độ máy đại diện không chép.

**Sao lưu tin nhắn (mã hoá):**
1. Trong cùng tab, bấm **Tạo khoá sao lưu**. App hiện **khoá khôi phục** (11 nhóm ký tự). Cất khoá này ở nơi an toàn, đánh dấu "Tôi đã cất khoá khôi phục", rồi bấm **Xong**.
2. Bật **Tự sao lưu định kỳ**, đặt số giờ giữa hai lần sao lưu và số bản muốn giữ. App chỉ sao lưu khi có tin nhắn mới.
3. Bấm **Sao lưu ngay** để sao lưu tức thì.
4. Để khôi phục, bấm **Danh sách bản sao lưu**, chọn **Khôi phục (gộp)**. Tin nhắn trong bản sao lưu được gộp vào dữ liệu hiện tại; tin đã có giữ nguyên.

Trên máy mới, nhập khoá khôi phục vào ô **Lưu khoá** trước khi khôi phục. **Hiện khoá khôi phục** sẽ hỏi mã khoá ứng dụng nếu bạn đã bật khoá ứng dụng.

Bản sao lưu được nén rồi mã hoá AES-256-GCM ngay trên máy, không kèm phiên đăng nhập hay cookie. Mất khoá khôi phục thì không ai mở được bản sao lưu, kể cả bạn. Thiết kế: [ADR 0008](adr/0008-idrive-e2-media-and-backup.md).

---

## 3. Giao diện dòng lệnh (TUI)

Khởi chạy:
```bash
./target/release/i-alo --tui --qr
```

| Phím tắt | Chức năng |
|---|---|
| `↑` / `↓` hoặc `k` / `j` | Di chuyển giữa các cuộc trò chuyện trong danh sách bên trái |
| `Enter` | Gửi tin nhắn đang soạn hoặc chuyển con trỏ vào ô nhập |
| Gõ ký tự bất kỳ | Tự động đưa con trỏ vào ô soạn thảo |
| `Esc` | Rời ô soạn thảo, quay lại danh sách hội thoại |
| `Tab` | Chuyển đổi qua lại giữa danh sách hội thoại và ô nhập |
| `r` | Đồng bộ lại danh bạ và tin nhắn mới |
| `h` | Tải thêm lịch sử tin nhắn của nhóm đang chọn |
| `x` | Đăng xuất và xóa `session.json` |
| `l` | Mở bảng xem log mạng (khi chạy kèm cờ `--dev`) |
| `q` | Thoát ứng dụng |

---

## 4. Tiện ích kiểm thử dòng lệnh (`test_fetch`)

Binary phụ `test_fetch` dùng để kiểm tra nhanh kết nối API trên phiên đã lưu mà không cần mở giao diện:

```bash
# Kiểm tra phiên và in danh sách hội thoại
cargo run --release --bin test_fetch

# Gửi thử tin nhắn cá nhân
cargo run --release --bin test_fetch -- --send <USER_ID> "Nội dung tin nhắn"

# Gửi thử tin nhắn nhóm
cargo run --release --bin test_fetch -- --send-group <GROUP_ID> "Nội dung tin nhắn"
```
