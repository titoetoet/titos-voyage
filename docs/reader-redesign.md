# Thiết kế lại Reader UI & Sửa lỗi Engine đọc sách (Titos)

> **Prototype tương tác:** mở trực tiếp [`docs/reader-ui-prototype.html`](./reader-ui-prototype.html) trên trình duyệt (chạy được cả hai chiều Dọc `1264×1680` và Ngang `1680×1264`).

Tài liệu này chốt quy chuẩn UI/UX mới cho **Trình đọc sách (Reader)** trên Kindle Oasis 3 (300 DPI), giải quyết triệt để tình trạng trùng lặp chức năng, panel cài đặt rối mắt che mất trang sách, và các lỗi thực thi của **Chữ đậm**, **Đổi font**, **Chữ to**, kèm checklist tối ưu hiệu năng toàn hệ thống cho giai đoạn tiếp theo.

> **Quy ước nhãn:** mọi chữ hiển thị trên Kindle là **tiếng Anh** (theo commit `a09463f`): `p. X/Y`, `Page X of Y`, `Send to Notes`… Tài liệu viết tiếng Việt, nhưng nhãn UI trích trong backtick là nhãn thật.

## 0. Hiện trạng code (đối chiếu ngày 2026-12-07)

Reader hiện tại đã đi được một phần đường tới thiết kế này (commit `6175bcb`, `309a12b`):

| Thành phần | Hiện tại | Thiết kế mới |
|---|---|---|
| TopBar | **Xong:** status row (`draw_status_bar`) + header `←` · tên sách / chương · `Search` · `Bookmark` | — |
| BottomBar | **Xong:** `Contents` · `Display` (biểu tượng là chữ `Aa`) · `Light` · `More`, nút đang mở có vạch trên đỉnh + chữ đậm | — |
| Scrubber | **Xong:** `‹` · `p. X/Y` · thanh kéo · `%` · `›` | Tự ẩn khi mở Drawer/Sheet (hiện Sheet chỉ phủ lên nó) |
| `More` | **Xong:** ở BottomBar (`Rotate screen`, `Full refresh`, `Go to page…`, `Image dithering`), menu mở phía trên scrubber (2026-12-11; trước đó phủ nửa phải scrubber, thanh kéo chạy vào menu) | — |
| Sheet `Aa` | **Xong:** tab `Font` · `Layout` · `Theme`, lưới chọn font inline; hàng cuối `Reset this book` · `Save as default` hiện ở cả 3 tab (2026-12-11) | — |
| Sheet `Light` | **Xong:** header `Screen Light` có nút `Auto`, `Frontlight` / `Warmth` (mức `N / 24`) với `−` slider `+`, cùng tên, cách ghi mức và nút `−`/`+` như nhóm `Screen Light` của Quick Panel (2026-12-11) | — |
| Contents / Bookmarks / Notes | **Xong:** `ContentsDrawer` native, dạng popup thẻ bo góc trên BottomBar (như Sheet `Aa`) | Bookmark chưa có đoạn trích |
| Book CSS (`Publisher`/`Reader`) | Toàn cục (`settings.reader.ignore_document_css`) | Theo từng sách |

Đã xong, **không cần làm lại** (các mục §3 bên dưới chỉ còn việc còn mở):
- `tool_bar.rs` và các `toggle_*_menu` của Plato đã gỡ.
- `font_files()` đã duyệt đệ quy (cờ `deep`, bỏ `fallback/` và dotfile) — `crates/document/src/blitz/style.rs`.
- `font_context()` đã giữ chung 1 `FontContext` cho mỗi thư mục font, đổi family chỉ gọi `set_generic_families`.
- Danh sách font lấy từ `fontique` (`document::family_names`) và được cache.
- `user_style_sheet()` đã phủ `body *` (gồm heading, section, ô bảng…), trừ `pre`/`code`/`kbd`/`samp`/`tt`.
- Cỡ chữ: bước `1.0 pt`, trần `28 pt` (`settings.reader.max_font_size`); `A−`/`A+` liên tiếp chỉ dàn trang 1 lần (`Action::ApplyFontSize`).
- Cỡ chữ có hiệu lực cả khi bật Publisher CSS: `adjust_book_css()` đổi `font-size` dạng `px`/`pt`/keyword sang `rem` (`relative_font_sizes`).
- Chữ đậm làm dày **nét glyph** (`embolden` nằm trong `GlyphKey`, `crates/document/src/blitz/paint.rs`), không còn dùng tone curve toàn trang. `tone_curve` còn lại chỉ phục vụ `ContrastTheme`.
- Đổi layout khi đang tìm kiếm: đã báo lý do (`search_busy`) thay vì im lặng.
- `ContentsDrawer`: popup thẻ bo góc nằm trên BottomBar như Sheet `Aa` (ngày 2026-12-08 thay cho ngăn kéo trái 84% / 56%), cao cố định cho cả 3 tab (danh sách `624 px` dọc: 6 chương / 4 bookmark / 2 note; `472 px` ngang); hàng đầu gộp tab và nút `✕`, không còn tên sách (đã có ở TopBar); tab `Chapters` (mục lục lồng, số trang, mục đang đọc tô nền) · `Bookmarks (N)` · `Notes (N)` (xóa bằng thùng rác), phân trang `Page X of Y`, nút lật trang cứng và vuốt ngang lật trang danh sách, chạm vào trang để đóng, chạm TopBar/BottomBar vẫn đi tới thanh (mở `Aa`/`Light`/`More` thì popup tự đóng); mở từ `Contents` và tên sách ở TopBar. Đã gỡ `toc_as_html` / `bookmarks_as_html` / `annotations_as_html`, CSS của chúng và hai mục `Annotations` / `Bookmarks` trong menu `More`. Số trang trong danh sách là số ước lượng theo vị trí (`pos / bytes_per_page`), có thể lệch 1 so với số trang ở header khi mục nằm cuối trang.
- Chrome theo prototype (`apps/home/src/view/reader/chrome.rs`): `TopBar` (cao `72 + 120 px`), `BottomBar` (`100 px` scrubber + `150 px` thanh nút), Sheet là thẻ bo góc viền đen nằm trên thanh nút. Danh sách control của Sheet dựng 1 lần (`items()`) dùng chung cho vẽ và chạm. `Font`: `Typeface` → lưới font inline (2 cột dọc / 3 cột ngang, `Built-in` / `Fonts folder`, phân trang), `A−`/`A+` + `N pt`, `Weight` 5 chấm. `Layout`: biểu tượng `Spacing` / `Margins`, `Alignment`, `Book CSS`. `Theme`: thẻ `Light`/`Dark` (dark mode chỉ còn ở đây), `Contrast` `Soft`/`Standard`/`High`; dưới cả 3 tab: `Reset this book` · `Save as default` (ghi font, cỡ, giãn dòng, lề, căn lề xuống `settings.reader`). `Light`: `Auto` ON/OFF, kéo `Brightness` thì tắt `Auto`.
- `More` chuyển xuống BottomBar, thêm `Go to page…` (`EntryId::GoToPage`); mở `More` thì đóng Sheet đang mở. Menu mở từ mép trên của scrubber, không che scrubber.
- Thanh chọn chữ (2026-12-11): `Note` dùng biểu tượng bong bóng lời (`message-square-text`) cho khác `To Notes` (sổ tay của app Notes); thêm `Copy`: chép đoạn chọn vào clipboard của Notes (`/var/local/notes/clipboard.txt`, `crossapp::copy_for_notes`), dán bằng `Paste` trong Notes. Titos không có clipboard riêng: ô tìm kiếm của Titos không có `Paste`.
- Cắt trang (2026-12-11): một glyph chỉ được vẽ khi đường cơ sở của nó nằm trong vùng chữ của trang (`GrayScene::on_page`), nên dấu chồng của tiếng Việt ở dòng đầu trang sau không lòi lên đáy trang này, và chân chữ của dòng cuối trang trước không lòi xuống đỉnh trang này (thấy rõ với dòng hẹp, ví dụ `line-height` 1.2).
- Đã gỡ phần đọc trang cố định (PDF/CBZ) của Plato khỏi reader (2026-12-08): `ZoomMode` / `ScrollMode`, `page_offset`, cuộn và phóng to bằng cử chỉ, cắt lề (`MarginCropper`, `CroppingMargins`), cờ `reflowable` / `synthetic` (luôn đúng với EPUB), `screen_margin_width`, `continuous_fit_to_width` và `EntryId::Dictionary`. Đổi layout gọi chung `Reader::relayout`. Metadata cũ vẫn đọc được: serde bỏ qua các khóa thừa (`zoomMode`, `croppingMargins`…), lần lưu sau sẽ xóa chúng (test `old_metadata_loads`).
- Quay lại sau khi nhảy (2026-12-08): sau mỗi lần nhảy có ghi lịch sử (link, chú thích, `Contents`, scrubber, `Go to page…`, kết quả tìm kiếm đầu tiên; **không** tính lật chương bằng `‹`/`›`) hiện chip `← p. N` ở lề dưới bên trái, vẽ cùng trang (không thêm lần refresh); chạm chip → `go_to_last_page`; chip tự ẩn sau 3 lần lật trang. `←` ở TopBar vẫn thoát reader.
- Quick Panel trong reader: chạm status row của TopBar hoặc vuốt xuống từ đó (khi ẩn thanh: vuốt xuống từ mép trên trang) mở `HomeQuickPanel` như Home/Global search; mở panel thì đóng Sheet/Contents/`More`. Công tắc của panel đi qua `Event::Select` tới app; `ToggleInverted` giờ báo cho reader trước khi đảo màu (`app.rs`) để ảnh giữ nguyên trong dark mode ngay lần vẽ đầu.
- `Aa → Layout → Progress` (`Off`/`Line`, mặc định `Off`, lưu ở `settings.reader.progress_line`): vạch tiến độ mảnh ở lề dưới trang, vẽ trong `Reader::render` cùng lần cập nhật trang. Dọc: thêm 1 hàng (Sheet `Aa` cao thêm ~124 px cho cả 3 tab); ngang: cột thứ 3 cạnh `Alignment` / `Book CSS`, không đổi chiều cao.
- Hiệu năng reader: `Reader::text` chỉ giữ chữ của các trang còn trong cache pixmap (≤ 3 trang); mục lục được resolve 1 lần (`document::book::ResolvedToc`, cache trong reader, xóa khi dàn trang lại / đổi tên trang) thay vì mỗi lần lật trang (`chrome_info`), `go_to_chapter`, `contents()`; `Reader::from_html` tìm link theo vị trí của thẻ trong HTML trước, chỉ quét từng trang khi không thấy.
- Full refresh: đếm theo lần **lật trang** thật (tới/lui, kết quả tìm kiếm kế), không tính đổi cài đặt / nhảy trang; dark mode mặc định `refresh-rate.inverted = 6` (trước là 2). `contrib/Settings-sample.toml` khi đó vẫn ghi `inverted = 2` (nay là `contrib/titos-sample.toml`, `[reading.full-refresh] every-dark = 6`).
- `KindleFramebuffer` đã có fast path 8bpp cho `draw_rectangle` (dùng `color.gray()`), `draw_framed_pixmap_lut`, `draw_framed_pixmap_contrast`, `invert_region`, `shift_region`.

---

## 1. Bản đồ chức năng (Single-Home — 0% trùng lặp)

Nguyên tắc thiết kế: **mỗi chức năng chỉ xuất hiện đúng 1 chỗ**, loại bỏ hoàn toàn các tàn dư PDF/CBZ của Plato còn sót (`ZoomMode`, `ScrollMode`) và nút giả (`Dictionary`).

| Khu vực | Thành phần | Chức năng độc lập |
|---|---|---|
| **TopBar** | `Mini Status` | Giờ · Wi-Fi · Pin (đồng nhất với Home & companion apps) |
| | `Back` · `Title / Chapter` | Thoát về Home; hiển thị tên sách & chương hiện tại |
| | `Search` · `Bookmark` | Tìm kiếm trong sách; đánh dấu trang (đồng bộ trực tiếp với `Contents → Bookmarks`) |
| **BottomBar** (4 nút) | `Contents` | Mở **Contents Popup** (gộp `Chapters`, `Bookmarks`, `Notes`) |
| | `Aa` | Mở **Sheet `Aa`** (`Font` · `Layout` · `Theme`) |
| | `Light` | Mở **Sheet `Light`** (`Brightness` · `Warmth` · `Auto`) |
| | `More` (`⋯`) | Menu tiện ích không trùng (`Rotate screen`, `Full refresh`, `Go to page…`, `Image dithering`) |
| **Scrubber** | Thanh tua trang | Hiển thị ngay phía trên BottomBar (`‹` · `p. X/Y` · slider · `%` · `›`); **tự ẩn** khi mở `Contents` hoặc Sheet `Aa`/`Light` |

### Luồng Note & Highlight (không mất thao tác cũ)
- **Tạo / sửa khi đang đọc**: nhấn giữ 1 từ và kéo để chọn đoạn → menu ngữ cảnh (`SelectionMenu` / `AnnotationMenu`) giữ nguyên `Explain`, `Highlight`, `Add Note`, `Send to Notes` (app Notes Markdown độc lập).
- **Xem & nhảy nhanh**: bấm **`Contents`** (thanh đáy) → tab **`Notes (N)`** — liệt kê toàn bộ highlight và ghi chú của sách hiện tại (`Info.reader.annotations`), chạm để nhảy trang hoặc chạm icon thùng rác để xóa.

---

## 2. Quy chuẩn giao diện E-ink & Thông số 300 DPI

### Thẩm mỹ tối giản cho E-ink
1. **Bỏ "button đóng khung" dày đặc**: các tùy chọn trong cùng nhóm nằm trên một **rãnh nền xám nhạt** (`#ECEBE5` / `GRAY14`), không viền cho các mục chưa chọn; chỉ mục đang chọn mới nổi lên với nền trắng + viền sắc nét (`px(2.5)` đen).
2. **Tab gạch chân tối giản**: các tab (`Chapters | Bookmarks | Notes` và `Font | Layout | Theme`) dùng chữ + thanh gạch chân `px(4)` cho tab đang mở, bỏ khung viên thuốc.
3. **Thanh đáy phẳng không khung lồng khung**: ngăn cách với trang sách bằng 1 đường kẻ mảnh phía trên; nút đang mở hiển thị vạch chỉ báo trên đỉnh + chữ đậm thay vì tô hộp đen đặc.
4. **Dark mode chỉ nằm ở 1 chỗ duy nhất**: `Aa → Theme` (xóa hoàn toàn khỏi menu `More ⋯`).

### Thông số kích thước `px(...)` (tham chiếu 300 DPI)
- **TopBar**: `148 px` (`54 px` mini status + `94 px` header), bỏ nút `More` ở góc phải (chuyển xuống BottomBar).
- **BottomBar**: `128 px` (4 cột đều nhau 25% chiều rộng).
- **Scrubber** (khi không mở Drawer/Sheet): `82 px` tích hợp ngay trên BottomBar.
- **Contents Popup** (thẻ bo góc trên BottomBar, cùng kiểu Sheet `Aa`):
  - Cao cố định cho cả 3 tab, phần trang sách phía trên vẫn lộ; chạm vào trang hoặc nút `✕` để đóng.
  - Danh sách dùng `crates/ui/src/list.rs`, **phân trang e-ink** (`‹ Prev · Page X of Y · Next ›`), hỗ trợ 2 nút cứng lật trang của Oasis để lật trang danh sách.
- **Sheet `Aa`** (full-width bám trên BottomBar, chiều cao cố định giữa 3 tab để tránh chớp màn hình):
  - Dọc (`1264×1680`): chiều cao **`~490 px`** (gộp Header + 3 tab gạch chân vào 1 hàng đầu).
  - Ngang (`1680×1264`): chiều cao **`~380 px`**, dùng bố cục 2 cột để giữ trống >54% trang sách.
  - **Tab `Font`**:
    - Dòng `Typeface` dạng thanh xám phẳng → chạm để chuyển **inline** bên trong Sheet sang lưới chọn font (2 cột dọc / 3 cột ngang, có nút `‹ Typeface` quay lại — bỏ hoàn toàn `MenuKind::DropDown` của Plato).
    - Cột `Size`: nút `A−` / `A+` (dải hiện có `5.5 – 28 pt`, bước `1.0 pt`).
    - Cột `Weight`: rãnh 5 chấm tăng dần kích thước (`Light`, `Normal`, `Medium`, `Bold`, `Heavy`) thay cho slider khó kéo trên e-ink.
  - **Tab `Layout`** (lưới 2×2 thoáng mắt):
    - `Spacing`: 4 **biểu tượng vẽ 3 dòng** thể hiện khoảng cách giãn dòng (`Tight`, `Normal`, `Relaxed`, `Wide`), nhãn mức đang chọn nằm cạnh tiêu đề.
    - `Margins`: 4 **biểu tượng khung trang** thể hiện độ rộng lề (`3 mm`, `5 mm`, `8 mm`, `10 mm`).
    - `Alignment`: 2 lựa chọn (`Left`, `Justify`).
    - `Book CSS`: 2 lựa chọn (`Publisher`, `Reader`).
  - **Tab `Theme`**:
    - 2 thẻ xem trước giấy **`Light`** / **`Dark`** (có chữ `Aa` và dấu check).
    - Rãnh chọn **`Contrast`** (`Soft` | `Standard` | `High`).
    - Hàng cuối là 2 text action nhỏ: `Reset this book` · `Save as default`.
- **Sheet `Light`**: chiều cao **`~310 px`**, thanh kéo `Brightness` và `Warmth` kèm nút `−` / `+` hai đầu và nút bật/tắt `Auto` ngay ở header sheet.

### Tái sử dụng Asset & Tích hợp Thư viện Home
- **Icon sẵn có trong `assets/icons/`**: `ui-list.svg`, `ui-sun.svg`, `ui-more-h.svg`, `ui-search.svg`, `ui-bookmark.svg`, `ui-bookmark-f.svg`, `ui-arrow-left.svg`, `ui-close.svg`, `ui-chevron-left.svg`, `ui-chevron-right.svg`, `ui-check.svg`, `ui-rotate-cw.svg`, `ui-refresh-cw.svg`, `ui-contrast.svg`, `ui-trash.svg`.
- **Với `BookMenu` ngoài Home** ([`apps/home/src/view/home/mod.rs`](../apps/home/src/view/home/mod.rs)): **không** lưu TOC vào `.metadata.json` và **không** bung danh sách chương trong menu ngữ cảnh. Nếu muốn xem mục lục từ Home, chỉ thêm 1 dòng `Contents` trong `BookMenu` để đọc lười (lazy) TOC từ file EPUB khi bấm (~15 ms) rồi mở chính `ContentsDrawer` này.

---

## 3. Việc còn mở trong Reader & Engine (`apps/home` + `crates/document`)

Những gì đã xong nằm ở §0; mục này chỉ còn việc chưa làm.

### 3.1. UI & Chrome (`apps/home/src/view/reader/`)
- Scrubber chưa tự ẩn khi mở Drawer/Sheet: Popup `Contents` và Sheet `Aa`/`Light` hiện chỉ vẽ đè lên vùng scrubber.
- Hàng bookmark trong `ContentsDrawer` chưa có đoạn trích của trang.
- `p. X/Y` ở scrubber và số trang trong Drawer là số ước lượng theo vị trí.

### 3.2. Book CSS & căn lề
- Chuyển `ignore_document_css` thành cài đặt **theo từng sách** (`ReaderInfo::publisher_styles: Option<bool>`, `None` = theo mặc định). Hiện `set_publisher_styles` ghi thẳng vào `context.settings.reader`, nên đổi cho 1 sách là đổi cho mọi sách.
- `Save as default` ghi giá trị của sách hiện tại xuống `titos.toml` (`[reading]`); `Reset this book` xóa giá trị riêng của sách.
- `adjust_book_css()` (`crates/document/src/blitz/style.rs`):
  - Chưa xử lý `style="text-align:…"` / `style="font-size:…"` viết trực tiếp trong thẻ.
  - Khối lồng trong `@media … { … }` đang được giữ nguyên, nên căn lề và cỡ chữ trong đó không được chỉnh.
  - `indented()` coi mọi `margin-left` khác 0 là trích dẫn và bỏ qua khối đó; nên đặt ngưỡng (ví dụ `≥ 1em`) để đoạn văn có lề nhỏ vẫn theo căn lề của reader.

## 4. Checklist Performance & Bug toàn dự án (nên làm sau Reader)

> Đối chiếu với code 2026-12-10: ✅ đã xong, ❌ còn mở, ? chưa kiểm. Fast path của `KindleFramebuffer`: xong (§0).

1. **Đồ họa & E-ink (`crates/platform`, `crates/graphics`, `crates/ui`)**:
   - ✅ `QuickPanelView` chỉ vẽ lại `slider_row`. `UpdateMode::Full` khi thả tay **giữ có chủ ý**: A2 để lại bóng của núm mà Gui không xoá trên Oasis 3 (chỉ hàng đó nháy).
   - ✅ `Font::plan()` giữ lại `HbBuffer`; font fallback đọc một lần mỗi process (`FALLBACK_FONTS`, `Box::leak` một lần); `RenderQueue` theo thứ tự (`4ce044f`).
2. **Chặn UI & Pin (`apps/home`, `system/`)**:
   - ✅ `PreparedSlot` không còn `rx.recv()` chặn UI thread. ? Clone DB trong `Home::rebuild()` (đã có "reading stats read once per change", `b82de26`).
   - ✅ `draw_status_bar`: `usb-ssh.sh` hỏi trên thread, kết quả giữ lại (`widgets::ssh_modes`); `titos.toml` đọc lại chỉ khi tệp đổi.
   - ✅ `kaf-holder.lua` chờ trên FIFO, không còn `sleep 30`. ? `usb-ssh.sh watch` (vòng vẫn ngủ 1–2 s ở vài chỗ).
3. **Đồng bộ hệ sinh thái & Bug nghiêm trọng**:
   - ✅ Settings ghi `connections.wifi` vào `titos.toml`; `titos.sh` không còn lưu/khôi phục `flAuto`.
   - ✅ Bàn phím của `apps/home` (`view/keyboard.rs`) là `ui::kbd::Kbd` (Telex, gợi ý Anh–Việt từ 2026-12-10). ❌ `metadata::make_query` chưa dùng `ui::text::fold` (vẫn bảng `LETTER_FORMS` riêng).
   - Vá các lỗi: ✅ `ReaderInfo::progress()` (chia số thực, chặn chia 0); ✅ `invert_region` cho ảnh trong dark mode ở `apps/audiobooks` & `apps/file-manager`. ? NULL deref trong `Font::patch()` (`crates/graphics/src/font/mod.rs`), out-of-bounds `trim_left`/`cut_point`, MT Protocol B reset tọa độ `(0, 0)` (`crates/platform/src/input.rs`).
