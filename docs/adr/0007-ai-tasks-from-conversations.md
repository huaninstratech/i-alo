# ADR 0007: AI tách công việc từ hội thoại

- **Trạng thái:** Đề xuất (Proposed)
- **Ngày:** 2026-12-01
- **Liên quan:** [ADR 0006](0006-os-credential-storage.md) (API key và endpoint AI)

## Bối cảnh

Người dùng muốn AI tự đọc các đoạn chat, phân loại hội thoại và tách ra những việc cần làm (được nhờ, hạn chót, cuộc hẹn, thanh toán…). Nội dung chat là dữ liệu của người khác, nên AI chỉ được đọc khi người dùng cho phép. Dịch vụ AI được chọn là DeepSeek V4.1 Flash qua gói OpenCode Go (không lưu dữ liệu, không dùng để huấn luyện).

## Quyết định

1. **Người dùng tự bật cho từng hội thoại** (INV-5). Mặc định tắt.
   - Bật bằng chuột phải hội thoại → **Bật AI tách công việc**.
   - Hộp thoại xác nhận nêu rõ host và model sẽ nhận nội dung. Ngoài ra phải bật công tắc tổng **AI tách công việc** trong Cài đặt → Tiện ích.
   - Sự đồng ý lưu ở bảng riêng `ai_thread_state`, kèm `consent_host`. Script Rhai và MCP không ghi được bảng này; chúng chỉ ghi được `thread_data`.
   - Đổi sang endpoint khác thì phải bật lại.
   - Hội thoại có tin nhắn tự huỷ không bật được.
2. **Dữ liệu gửi đi:**
   - Văn bản và tên người gửi của tin mới; tin của chính người dùng ghi là "TÔI".
   - Tối đa 8 tin trước đó để làm ngữ cảnh.
   - Các việc đang mở của hội thoại.
   - Tối đa 40 tin mỗi lượt, mỗi tin ≤400 ký tự, tổng ≤12.000 ký tự. Tin chưa vừa sẽ chờ lượt sau, không bỏ sót.
   - Không gửi ID người dùng, số điện thoại, ảnh hay tệp.
   - Dữ liệu gói thành JSON bằng `serde_json`, nên nội dung tin không thể "thoát" ra ngoài khối dữ liệu để ra lệnh cho model.
3. **Kết quả:**
   - Model trả về JSON `{thread_category, new_tasks[], completed[]}`.
   - `parse_and_validate` kiểm tra kết quả:
     - bỏ khối `<think>` và khung code;
     - bỏ việc có mã tin lạ hoặc độ tin cậy dưới 0,4;
     - giới hạn 10 việc mỗi lượt;
     - kiểm tra hạn chót: không quá 1 ngày trong quá khứ, không quá 2 năm tới.
   - Đọc lỗi thì hỏi lại một lần. Lỗi 3 lần liên tiếp thì bỏ qua lô đó.
   - Chống trùng bằng `dedupe_key`: tiêu đề chuẩn hoá rồi băm SHA-256.
   - AI chỉ được đóng việc do AI tạo.
4. **Không bao giờ tự gửi tin** (INV-6). AI chỉ tạo, đóng hoặc gợi ý nhãn cho dữ liệu trên máy.
5. **Lịch chạy:**
   - Worker kiểm tra mỗi 30 giây.
   - Một hội thoại tới lượt khi có ≥8 tin mới, hoặc chat im 3 phút, hoặc có tin đã chờ quá 15 phút. Mỗi hội thoại cách nhau ít nhất 2 phút. Mỗi vòng xử lý tối đa 3 hội thoại.
   - Mặc định tối đa 30 lượt gọi mỗi giờ, đếm theo `ai_runs`.
   - Trần token mỗi ngày (mặc định 2.000.000, 0 là bỏ trần), tính theo ngày lịch của máy:
     - Kiểm tra trước mỗi vòng chạy và trước mỗi lần tóm tắt. Một vòng đã được phép bắt đầu thì chạy hết, nên tổng trong ngày có thể vượt trần đúng bằng số token của vòng đó.
     - Mỗi dòng `ai_runs` tính số token nhà cung cấp báo về, cộng cả hai lần gọi khi có thử lại. Lần AI trả lời nhưng không đọc được vẫn ghi token.
     - Dòng không có số token nào thì ước lượng `prompt_chars / 2`. Lần gọi không nhận được trả lời ghi `prompt_chars = 0` nên không tính.
   - Gặp lỗi thì giãn nhịp 1/2/5/15/60 phút, theo `Retry-After` nếu có. Key bị từ chối (401/403) thì dừng và báo.
   - Con trỏ chỉ tiến sau khi đã lưu xong. Trước khi lưu, app kiểm tra lại sự đồng ý trong cùng transaction.
6. **Lưu trữ** (schema v3): `ai_tasks`, `ai_thread_state`, `ai_runs` (nhật ký, giữ 30 ngày). Cài đặt hiển thị 100 dòng `ai_runs` mới nhất; nhật ký không lưu nội dung tin nhắn hay câu trả lời của AI.
7. **Phân loại:**
   - AI gợi ý một trong 6 nhãn sẵn có.
   - Nếu bật "Tự gắn nhãn", độ tin cậy ≥0,75 và hội thoại chưa có nhãn do bạn đặt, app gắn nhãn vào `thread_labels`; thư mục chat theo nhãn dùng được ngay.
   - Nhãn "Trả lời sau" không bao giờ tự gắn.
8. **Giao diện:**
   - Mục **Công việc** trên thanh bên trái, có huy hiệu đếm việc quá hạn hoặc mới.
   - Bộ lọc: Đang mở, Quá hạn, Hôm nay, Đã xong, Đã bỏ qua.
   - Thao tác: Xong, Bỏ qua, Mở lại, Sửa hạn, Đến tin gốc.
   - Đến hạn thì hiện thông báo; nội dung được che khi app đang khoá.
   - Có danh sách các hội thoại AI đang đọc, với nút "Chạy ngay", "Tóm tắt" và "Tắt".
9. **Tóm tắt hội thoại** (thay nút "Tóm tắt nhóm (sắp có)" dùng `StubProvider`):
   - Dùng chung sự đồng ý ở mục 1: `summarize_thread` kiểm tra `is_enabled` và `consent_host` trước khi gửi bất kỳ request nào. Hội thoại chưa bật thì GUI mở hộp thoại đồng ý, rồi worker tóm tắt sau khi đã lưu sự đồng ý.
   - Gửi tối đa 80 tin gần nhất, giữ các tin mới nhất trong 12.000 ký tự, cùng quy tắc "TÔI" và JSON như mục 2. Không gửi việc đang mở.
   - Kết quả là văn bản thuần (bỏ `<think>` và khung code, tối đa 4.000 ký tự). App chỉ hiển thị, không tạo việc, không gửi tin.
   - Mỗi lần tóm tắt ghi một dòng `ai_runs` với `outcome = summary`, tính vào giới hạn lượt gọi mỗi giờ và trần token mỗi ngày.
   - "Lưu vào ghi chú nhóm" chỉ ghi khi người dùng bấm, thêm xuống cuối ghi chú hiện có.

10. **Tab Công việc dạng Kanban, gom theo khách hàng** (schema v5):
   - **Cột:** Cần làm / Đang làm / Xong / Bỏ qua. "Đang làm" là cột `ai_tasks.is_started`, không phải giá trị `status` mới. Nhờ vậy việc đang làm vẫn là `open` với mọi truy vấn cũ: chống trùng, nhắc hạn, AI tự đóng việc.
   - **Tag khách hàng:** bảng `thread_tags (thread_id, tag)`. Nhiều hội thoại dùng chung một tag. Việc lấy tag của hội thoại lúc đọc (JOIN), nên việc mới của nhóm tự vào tag, và đổi tag thì việc cũ đi theo. Hội thoại chưa gắn tag tự là một nhóm.
   - **Nhắc tên (@mention):**
     - Tin trong lô có `@<tên tài khoản>` hoặc `@All` được đánh dấu `"mentions_me": true` trong dữ liệu gửi AI, để AI biết đó là việc của người dùng.
     - Việc tạo từ tin như vậy có `ai_tasks.is_mention = 1`, hiện nhãn "@ Nhắc tôi" và vào mục "@ Nhắc tên tôi".
     - Nhận diện theo chữ trong tin (Zalo ghi mention thành `@Tên`), khớp tối đa 3 từ đầu của tên hiển thị. Lý do: danh sách `mentions` của tin không được lưu trong SQLite.
     - Việc đang mở chưa có cờ được xét lại mỗi lần nạp danh sách (`backfill_mentions`), để việc tạo trước schema 5 hoặc lúc chưa biết tên tài khoản vẫn vào đúng mục.
   - **Đến tin gốc:** nếu tin gốc chưa nằm trong bộ nhớ, worker đọc lịch sử của hội thoại từ SQLite (`WorkerCmd::LoadStoredHistory`, không gọi Zalo) rồi giao diện mới nhảy tới tin. Phần gộp này không chạy thông báo hay script, khác với `ThreadsUpdated`.
   - Bước nâng cấp v5 kiểm tra cột trước khi thêm, nên chạy lại được.

## Hệ quả

- **Tích cực:**
  - Việc cần làm nằm cùng một chỗ, dẫn về đúng tin gốc.
  - Người dùng biết chính xác hội thoại nào được gửi và gửi tới đâu.
- **Tiêu cực:**
  - Nội dung hội thoại được bật sẽ tới nhà cung cấp AI.
  - Model có thể hiểu sai hoặc bị lừa bởi nội dung tin nhắn (prompt injection). Hậu quả chỉ là hiển thị sai, có thể hoàn tác.
  - Chi phí tính theo hạn mức của gói Go.
  - Mỗi thiết bị có DB riêng: bật AI ở nhiều máy sẽ gọi AI nhiều lần cho cùng hội thoại.
- **Việc tiếp theo:**
  - Cho tạo việc thủ công.
  - Mở công việc qua MCP/REST.
  - Cho script Rhai tạo việc.
  - Chuyển cờ `__llm_read_attachments` sang bảng được bảo vệ.

## Phương án đã cân nhắc

| Phương án | Lý do không chọn |
| :--- | :--- |
| Đọc mọi hội thoại, cho tắt từng cái | Người dùng chọn "chỉ hội thoại tôi bật"; giảm dữ liệu gửi đi. |
| Lưu đồng ý trong `thread_data` | Script và MCP ghi được bảng này, nên có thể tự bật AI mà người dùng không biết. |
| Dùng `message_reminders` làm danh sách việc | Bảng đó xoá dòng khi nhắc xong. |
| Gọi `opencode run` | Đó là một agent có thể chạy lệnh; nội dung chat không tin cậy có thể điều khiển nó. |
