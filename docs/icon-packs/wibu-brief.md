# Brief: icon pack "Wibu" cho Titos (Kindle)

## Bối cảnh

Titos là giao diện đọc sách chạy trên Kindle (màn hình e-ink trắng đen, 1264 × 1680 px, ~300 ppi).
Titos cho phép thay toàn bộ icon bằng một **icon pack**: một thư mục SVG, mỗi file trùng tên với icon gốc.
File nào pack không có thì Titos dùng icon gốc, nên có thể giao theo đợt.

Mình cần một pack phong cách **anime / manga ("wibu")**: dễ thương, vui, nhưng vẫn **đọc ra nghĩa ngay** ở cỡ nhỏ trên giấy điện tử.

## Hướng phong cách

- Cảm hứng manga trắng đen: nét mực, screentone (chấm lưới), hiệu ứng manga (giọt mồ hôi, dấu "!", tia sáng ✦, đường tốc độ, má hồng bằng gạch chéo).
- Linh vật chung của pack (gợi ý: một bé mèo / cáo / chibi tự thiết kế) xuất hiện ở các icon "có hồn": home, library, settings, smile, heart, star, sudoku, logo… Các icon chức năng (mũi tên, check, x, plus…) giữ đơn giản, chỉ thêm chút "chất" (đầu nét tròn, tai mèo nhỏ, ✦).
- Chi tiết gợi ý: wifi thành tai mèo phát sóng, battery có mặt chibi (đầy = vui, gần hết = mệt), moon có mèo ngủ "zZ", trash là thùng rác có mặt, search là kính lúp có mắt lấp lánh, bookmark có nơ, heart/star kiểu sticker.
- **Tự sáng tác hoàn toàn.** Không dùng nhân vật, logo, hay hình có bản quyền của anime/manga có thật (không Pikachu, Totoro, Doraemon…). Không vẽ lại art của người khác.

## Ràng buộc kỹ thuật (bắt buộc)

1. **SVG**, `viewBox="0 0 24 24"`, `width="48" height="48"`, mỗi icon một file.
2. **Chỉ đen và trắng** (xám được nhưng hạn chế). Titos dùng icon như **mặt nạ mực**: đen = mực, trắng/trong suốt = nền, xám = mực nhạt. Titos tự tô màu icon (có chỗ vẽ trắng trên nền đen), nên **màu trong SVG bị bỏ qua**, đừng dựa vào màu để phân biệt.
3. Icon hiển thị **40–64 px** trên máy (đôi khi nhỏ hơn). Nét **≥ 1.8 đơn vị** trong viewBox 24 (≈ 3 px). Khoảng hở giữa hai nét ≥ 1.5 đơn vị. Không chi tiết lắt nhắt; screentone chỉ dùng ở mảng lớn.
4. Hình nằm giữa, chừa lề ~1–2 đơn vị, các icon có **độ "nặng" thị giác đều nhau** (đặt cạnh nhau trên một hàng không cái nào to/đậm hẳn).
5. SVG sạch: không ảnh nhúng (PNG/base64), không font/text (chữ phải chuyển thành path), không filter/blur/gradient/mask/clipPath, không CSS ngoài. Chỉ `path`, `circle`, `rect`, `line`, `polyline`, `polygon`, `g`.
6. **Tên file giữ đúng như danh sách bên dưới**, thêm tiền tố `ui-` và đuôi `.svg`: ví dụ `wifi` → `ui-wifi.svg`.
7. Cặp **thường / đặc** (`bookmark` / `bookmark-f`, `heart` / `heart-f`, `star` / `star-filled`, `library` / `library-f`, `apps` / `apps-f`, `file` / `file-f`, `home` / `home-o`, `play` / `play-filled`, `pause` / `pause-bold`, `shift` / `shift-on`) phải là **cùng một hình**, chỉ khác viền ↔ tô đặc, vì Titos dùng chúng để báo trạng thái bật/tắt.
8. Dải trạng thái phải đọc ra mức: `wifi-1` < `wifi-2` < `wifi` (yếu → mạnh), `wifi-off` có gạch chéo/biểu cảm "mất sóng".

Mẫu icon gốc để tham khảo cỡ và nét (phong cách Lucide):

```svg
<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><path d="M2 8.8a15 15 0 0 1 20 0"/><path d="M5 12.6a10.5 10.5 0 0 1 14 0"/><path d="M8.5 16.3a5.2 5.2 0 0 1 7 0"/><circle cx="12" cy="20" r="1.2" fill="black"/></svg>
```

## Danh sách 152 icon (tên không có `ui-` / `.svg`)

**Điều hướng (16):** arrow-left, arrow-up, arrow-up-down, chevron-left, chevron-right, chevron-up, chevron-down, chevrons, corner-down-left, triangle-left, triangle-right, forward, external-link, maximize, minimize, swap

**Hệ thống & trạng thái (37):** wifi, wifi-1, wifi-2, wifi-off, bluetooth, battery, battery-wide, bolt (đang sạc), airplane, usb, ssh-usb, ssh-wifi, drive, chip, power, lock, logout, thermometer, gauge, sun (đèn nền), sun-auto (đèn tự động), moon (ngủ / ban đêm), contrast, clock, calendar, database, monitor, laptop, smartphone, terminal, globe, download, upload, refresh, refresh-cw, rotate, rotate-cw

**Đọc sách (19):** book, book-open, reader, library, library-f, bookmark, bookmark-f, dictionary, page-turn, history, notebook-pen, note, note-edit, newspaper, rss, rss-bold, flashcards, tag, layers

**Ứng dụng & media (23):** home, home-o, apps, apps-f, settings, gear, sliders, tools, calculator, sudoku, chart, camera, image, headphones, file-audio, play, play-filled, pause, pause-bold, skip-back, skip-forward, rewind, logo (logo Titos: có thể là linh vật của pack)

**Soạn thảo & thao tác (26):** brush, pencil, eraser, type, keyboard-down, shift, shift-on, tilde, scissors, copy, clipboard-paste, undo, redo, delete (xoá ký tự), trash, edit, search, plus, minus, x, close, check, check-check, circle-check, circle-x, square-check

**Khác (17):** info, dots, more, more-h, more-v, star, star-filled, heart, heart-f, smile, sparkle, lightbulb, target, pin, link, eye, message-square-text

**Danh sách & tệp (14):** list, list-ul, list-ordered, grid, layout, layout-grid, layout-list, file, file-blank, file-f, folder, folder-open, folder-plus, folder-input

## Tranh cho layout Wibu (tuỳ chọn)

Settings → Home → Home layout → **Wibu** là một trang chủ dạng thẻ kiểu khung truyện manga (banner logo, thẻ "Reading", 5 ô tắt chỉ có icon, một thẻ Library + Suggestions ở cột trái, Insights và một tranh ở cột phải). Viền nét mực nhạt của các thẻ (không đổ bóng) do Titos tự vẽ, pack không cần làm. Titos có sẵn tranh mặc định cho các ô này (`assets/icons/art-*.png`: linh vật ngủ dưới gốc cây, đọc sách trên đồi, ngồi trên gốc cây, đi về làng). Pack có thể kèm **tranh của riêng nó** cùng tên: file của pack được dùng thay tranh của Titos.

| File | Vị trí | Khung tối đa (px, màn 1264 × 1680) |
|---|---|---|
| `art-banner.png` | bên phải banner, cạnh logo "Titos" | 900 × 190 |
| `art-reading.png` | bên phải thẻ "Reading" | 360 × 260 |
| `art-insights.png` | góc trên phải thẻ Insights | 180 × 80 |
| `art-suggestions.png` | cột phải, dưới thẻ Insights, cạnh thẻ Library + Suggestions (ngoài thẻ, trên nền) | 470 × 330 |
| `art-corner.png` | góc dưới trái, bên trái thanh điều hướng (ngoài thẻ, trên nền; Titos chưa có tranh mặc định) | 220 × 150 |

- PNG xám (hoặc SVG), **nền trắng** (trắng = nền thẻ). Titos thu nhỏ tranh cho vừa khung, giữ tỉ lệ, canh **góc dưới phải** (`art-corner.png`: **góc dưới trái**), nên vẽ đúng tỉ lệ khung để khỏi hụt.
- E-ink 16 mức xám: nét mực rõ, mảng xám lớn ít; tránh xám mịn/gradient (bị sọc).
- Logo ở banner và icon cạnh chữ "Reading" là `ui-logo.svg` của pack (linh vật).
- Vẫn **tự sáng tác hoàn toàn** như phần icon: không Totoro, không mèo xe buýt, không bìa/nhân vật Ghibli, không logo Kindle.

## Giao hàng

- **Đợt 1 (duyệt phong cách):** 12 icon: home, library, book-open, settings, search, wifi, battery, moon, bookmark + bookmark-f, trash, arrow-left. Kèm một bảng xem trước PNG: tất cả icon ở 48 px và 24 px, đen trên trắng **và** trắng trên đen.
- **Đợt 2:** đủ 152 icon, thư mục `wibu/` chứa các file `ui-*.svg`, kèm bảng xem trước như trên.
- Kiểm tra trước khi giao: mở bảng 24 px, nếu icon nào không nhận ra trong 1 giây thì đơn giản hoá.

## Cài thử (cho bên Titos)

Chép thư mục `wibu/` vào `/mnt/us/icons/` trên Kindle, rồi Settings → Home → Icons → **wibu**. Icon đổi khi rời Settings.
