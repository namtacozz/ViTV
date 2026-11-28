# ViTV v1.0.0

Bộ gõ tiếng Việt thuần native cho Windows viết bằng Rust, siêu nhẹ (~3–6 MB RAM khi chạy nền), tích hợp giao diện cài đặt Cozy dạng WebView2 tải theo yêu cầu (đóng cửa sổ cài đặt sẽ giải phóng hoàn toàn WebView2).

## Tính năng chính

- **7 kiểu gõ tiếng Việt**: Telex, VNI, VIQR, Telex đơn giản, Telex đơn giản 2, Telex + VNI và Tự định nghĩa.
- **5 bảng mã gọn nhẹ**: Unicode (dựng sẵn), Unicode tổ hợp, VNI Windows, TCVN3 (ABC), VIQR.
- **Bộ xử lý tiếng Việt thông minh**:
  - Đặt dấu kiểu mới (`oà, uý, uỵ`) hoặc kiểu cũ (`òa, úy, ụy`), đặt dấu tự do, tự động viết hoa đầu câu.
  - Gõ `w` đứng riêng thành `ư`, gõ `ww` hoàn tác thành `w`; hoàn tác dấu gõ lặp và khôi phục từ gốc bằng phím tắt.
  - Kiểm tra chính tả tiếng Việt nâng cao, tự bảo toàn từ tiếng Anh phổ biến và tự phục hồi gõ tiếng Việt khi xóa lỗi bằng Backspace.
- **Tương thích ứng dụng & game**:
  - Tự nhớ chế độ `V / E` riêng theo từng ứng dụng (không bị nhầm bởi thanh taskbar).
  - Tự nhận diện trình duyệt Chromium (sửa lỗi tự hoàn thiện thanh địa chỉ) và chế độ Game (gửi ScanCode).
  - Tùy chỉnh chiến lược gửi phím cho từng ứng dụng đặc biệt (`Mặc định`, `Sửa lỗi trình duyệt`, `Chế độ Game`, `Clipboard`, `Tắt gõ tiếng Việt`).
- **Trải nghiệm tinh gọn**:
  - Phím tắt chuyển Anh/Việt linh hoạt (mặc định `Ctrl + Shift`, hỗ trợ cả tổ hợp như `Alt + Z` không kích hoạt menu ứng dụng).
  - Biểu tượng khay hệ thống dạng chữ `V` / `E` trong suốt: nhấn 1 lần để đổi `V / E`, nhấn đúp để mở Cài đặt, nhấn chuột phải mở menu Cozy native.
  - 6 âm thanh thông báo Cozy tổng hợp trực tiếp trong bộ nhớ qua WinMM `waveOut` (độ trễ < 5 ms).
  - Giao diện Sổ Tay Tai Thẻ với 2 chế độ màu Sáng (Kem ấm) và Tối (Đen than dịu mắt), tự theo giao diện Windows.

## Cài đặt & Sử dụng (Bản Portable)

1. Giải nén và chạy trực tiếp `ViTV.exe` (không cần cài đặt).
2. Cấu hình tự lưu vào file `config.json` nằm cạnh `ViTV.exe` (nếu thư mục chỉ đọc sẽ tự lưu tại `%APPDATA%\ViTV\config.json`).
3. Tham số dòng lệnh:
   - `ViTV.exe --silent`: Khởi động ẩn dưới khay hệ thống, không mở cửa sổ cài đặt.
4. Để gõ tiếng Việt trong các ứng dụng chạy quyền Administrator (Task Manager, terminal nâng quyền, một số game), bật **Chạy với quyền admin** trong tab **Hệ thống**. Khi bật cùng **Khởi động cùng Windows**, ViTV tự tạo tác vụ Windows Task Scheduler để khởi động nâng quyền không hiện hộp thoại UAC.

## Yêu cầu hệ thống

- Windows 10 (1809+) hoặc Windows 11 (64-bit).
- Microsoft Edge WebView2 Runtime (đã có sẵn trên Windows 11 và Windows 10 cập nhật mới).
