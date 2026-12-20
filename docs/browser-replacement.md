# Thay thế Primitive Browser (`kb-kindle`) trong Titos

> Tài liệu đặc tả kỹ thuật cho kỹ sư/agent thực hiện việc gỡ bỏ hoặc thay thế **Primitive Browser** (`kb-kindle`) trên Kindle Oasis 3 (FW 5.18.2). Đối chiếu codebase ngày `2026-12-08`.

> **Quy ước nhãn:** mọi chữ hiển thị trên Kindle là **tiếng Anh** (theo `docs/reader-redesign.md`), trích trong backtick khi là nhãn UI thật (ví dụ `Open in Browser`, `Full page`, `Back`).

---

## 1. Mục tiêu & Hiện trạng (đối chiếu 2026-12-08)

Hiện tại Titos không tự render web ngoài Feeds/EPUB mà gọi **Primitive Browser** (`kb-kindle` bản `0.3.0`, cài tại `/mnt/us/browser`) thông qua `system/apps/browser.sh`.

### Tác động tới các service còn lại: Không ảnh hưởng

- **Các service hệ thống Kindle** (`mesquite`, `browserd`, `powerd`, `volumd`, `wifid`, `lipcd`) hoàn toàn không phụ thuộc vào `kb-kindle`. Các luồng gốc của Amazon (đăng nhập, Wi-Fi captive portal…) vẫn dùng stack riêng của máy như bình thường.
- **Các daemon & app nền của Titos** (`system/custom-mode.sh`, `system/titos.sh`, `system/scripts/power-watch.sh`, `system/scripts/usb-ssh.sh`, `system/kaf-holder.lua`, `audiobooks`, `titos-rescue`) không gắn cứng với `kb-kindle`. Vòng lặp `next_app` / `run_app` trong `system/titos.sh` chỉ chạy `apps/<name>.sh` bất kỳ nếu tồn tại.

### 6 điểm chạm duy nhất trong repo

Toàn bộ repo Titos chỉ tham chiếu tới Primitive Browser tại 6 chỗ:

1. `system/apps/browser.sh` — launcher chạy `/mnt/us/browser/kb-kindle`, bật Wi-Fi qua `lipc-set-prop com.lab126.cmd wirelessEnable 1`, đọc `/tmp/titos-browser-url` để ghi đè `start.txt` và đang có race `sleep 8` để khôi phục `start.txt` (xem thêm `docs/restructure.md` §3.2).
2. `apps/home/src/view/home/mod.rs` — hằng `BROWSER_URL_FILE = "/tmp/titos-browser-url"` và `open_in_browser()` ghi URL bài Feeds rồi gửi `Event::Select(EntryId::LaunchApp("browser".to_string()))`.
3. `apps/home/src/view/home/apps.rs` — hàm `apps()` ánh xạ `"browser" => ("Browser".to_string(), "globe")` khi quét thư mục `apps/*.sh`.
4. `apps/settings/src/app.rs` — mảng `APPS` có dòng `("Browser", "globe", "/mnt/us/browser", "/mnt/us/browser/data")` và hàm `storage()` cộng `sys::du("/mnt/us/browser")`.
5. `mise.toml` — biến `BROWSER_VERSION` và task `[tasks."kindle:browser-install"]` tải release từ `PrimitiveOS/kindle-primitive-browser`.
6. `apps/home/src/feeds.rs` — hàm `article_html()` chứa câu nhắc `"Open the article in the browser to read it all."` khi chỉ có tóm tắt từ feed.

### Lợi ích phụ khi gỡ `kb-kindle`

- Loại bỏ vòng lặp poll `thread::sleep(Duration::from_secs(1))` trong `primitive-browser/crates/kb-kindle/src/main.rs`.
- Xóa hẳn race `sleep 8` khôi phục `start.txt` trong `system/apps/browser.sh`.
- Giải phóng dung lượng `/mnt/us/browser` trên máy và bỏ hẳn thao tác cài đặt ngoài (`kindle:browser-install`).

---

## 2. Ràng buộc bắt buộc

### 2.1. Xung đột bản quyền (Tuyệt đối tuân thủ)

- `primitive-browser/Cargo.toml` phát hành dưới giấy phép **`PolyForm-Noncommercial-1.0.0`**.
- Toàn bộ Titos (`NOTICE.md`, `crates/document/Cargo.toml`, `apps/multicall/Cargo.toml`) dùng **`AGPL-3.0-or-later`**.
- Hai giấy phép này **xung đột nhau**. **Tuyệt đối không copy, trích ghép hay phụ thuộc code từ `primitive-browser/crates/kb-*` vào Titos.** Chỉ dùng các crate upstream có giấy phép tương thích (`MIT`, `Apache-2.0`, `MPL-2.0`).

### 2.2. Giới hạn phần cứng & Kiến trúc binary

- **Kindle Oasis 3 (FW 5.18.2):** RAM 512 MB, phân vùng `/var/local` chỉ **232 MB**.
- **Lưu ý kiến trúc `apps/multicall` vs `apps/home`:**
  - `apps/home` đã link sẵn `crates/document` (kéo `blitz-dom`, `blitz-html`, `blitz-paint`, `stylo`, `taffy`, `parley`, `tiny-skia`, `skrifa`, `image`).
  - `apps/multicall` (`titos-apps`) cố ý chỉ gom các app nhẹ dựa trên `crates/ui` và **không** kéo `crates/document` (được kiểm tra qua `cargo tree -p calculator` theo `docs/restructure.md` §2.7).
  - Do đó, mọi tính năng duyệt web / tải trang đầy đủ dùng Blitz **nên đặt trong `apps/home`** để dùng chung đúng một bản copy engine Blitz/Parley, tránh nhân đôi binary trên `/var/local` và không làm phình `apps/multicall`.

### 2.3. Quy ước nhãn UI

- Toàn bộ chữ hiển thị trên UI Kindle phải là **tiếng Anh**, ngắn gọn, đồng nhất với phong cách hiện tại của Reader và Home.

---

## 3. Hạ tầng Titos đã có sẵn (Tái sử dụng trực tiếp)

Không cần dựng lại từ đầu; các khối cốt lõi đã chạy ổn định trên Kindle:

- **Engine HTML/CSS + CPU rasterizer (`crates/document/Cargo.toml`, `crates/document/src/blitz/mod.rs`):**
  - Đã ghim phiên bản đồng bộ: `blitz-html = "=0.3.0-beta.4"`, `blitz-dom = "=0.3.0-beta.4"`, `blitz-paint = "=0.3.0-beta.4"`, `blitz-traits = "=0.3.0-beta.4"`, `parley = "=0.12.0"`, `anyrender`, `tiny-skia`, `skrifa`, `image`.
  - `crates/document/src/blitz/mod.rs` đã có sẵn `open(path)` (hỗ trợ HTML/XHTML kèm tài nguyên nội bộ qua `Files::Dir`) và `from_html(html)` trả về `Box<dyn Book>` (`BlitzBook`).
- **Bàn phím ảo E-Ink (`crates/ui/src/kbd.rs`, `crates/ui/src/telex.rs`):**
  - `Kbd` đã có sẵn `Mode` cho địa chỉ (`/.`), tùy biến nút `Enter`, bộ gõ Telex (`Kbd::with_telex`), và tối ưu partial refresh từng phím. Không cần viết bàn phím mới.
- **Pipeline Feeds hiện có (`apps/home/src/feeds.rs`, `apps/home/src/view/reader/mod.rs`):**
  - Đã có `fetch_article` và `prefetch_articles` (chạy bằng `curl` của hệ thống), cache bài tại `/var/local/titos/feeds/articles/`, dựng HTML qua `article_html()`, và mở trực tiếp bằng `Reader::from_html`.

---

## 4. Phương án 1 (Khuyến nghị triển khai trước — Hướng nhẹ): Bỏ browser rời, thêm chế độ Full Page trong Reader

Mục tiêu: thay thế hoàn toàn nhu cầu `Open in Browser` từ Feeds ngay bên trong Reader của Titos, gỡ sạch `kb-kindle` mà không tăng đáng kể kích thước binary hay phức tạp hóa hệ thống.

### 4.1. Luồng kỹ thuật

1. **Nâng cấp tách bài sạch (`Reader view`):**
   - Dùng crate `dom_smoothie` (`MIT`, xây trên `dom_query`/`html5ever`) để trích xuất nội dung bài viết chính xác hơn (giữ được cấu trúc, hình ảnh, chú thích tốt hơn), tiến tới thay thế bộ lọc HTML thủ công `sanitize_html` trong `apps/home/src/feeds.rs` (đúng định hướng của `docs/restructure.md`).
2. **Chế độ tải trang đầy đủ (`Full page`):**
   - Khi người dùng chọn `Open original` / chuyển sang chế độ `Full page` từ bài Feeds (hoặc từ menu `More` trong Reader):
     - Tải HTML gốc của URL kèm CSS và ảnh liên quan (dùng `curl` sẵn có hoặc `ureq` v3 + `rustls`) lưu vào thư mục tạm/cache cho trang đó.
     - Nạp qua `BlitzBook` dùng `Files::Dir` (`crates/document/src/blitz/mod.rs`) để Blitz tự áp CSS và hiển thị đầy đủ hình ảnh/bảng biểu.
     - Cho phép chuyển qua lại giữa `Reader view` (nội dung đã làm sạch) và `Full page` (trang gốc).
3. **Điều hướng link cơ bản & Back:**
   - Khi tap vào thẻ `<a href="http(s)://...">` trong chế độ đọc bài/web: resolve URL tương đối dựa trên base URL của trang (bằng crate `url`), tải và mở trang đích ngay trong Reader.
   - Lưu stack lịch sử URL/trang đã mở để hỗ trợ quay lại (`Back`) — có thể tận dụng cơ chế lịch sử / chip quay lại hiện có của `Reader`.

### 4.2. Checklist triển khai Phương án 1

- [x] **Feeds & Extractor (`apps/home/src/feeds.rs`):**
  - Tích hợp `dom_smoothie` (hoặc giữ fallback an toàn khi trang lỗi/không trích xuất được).
  - Bổ sung helper tải trọn trang + tài nguyên cục bộ (`Files::Dir`) phục vụ `Full page`.
  - Cập nhật câu nhắc trong `article_html()` (thay thông báo mở browser ngoài bằng hướng dẫn chuyển sang `Full page` hoặc mở trực tiếp).
- [x] **Reader (`apps/home/src/view/reader/`):**
  - Thêm trạng thái nguồn web (`article_url`, chế độ `Reader view` / `Full page`, history stack URL).
  - Xử lý tap link `http(s)://` khi đang xem trang web và nút/chip `Back` quay về trang trước.
  - Báo rõ khi offline hoặc tải thất bại (không làm treo UI).
- [x] **Home (`apps/home/src/view/home/mod.rs`, `apps.rs`):**
  - Cập nhật `open_in_browser()` (hoặc đổi tên/hành vi thành mở `Full page` trong `Reader`), bỏ ghi `/tmp/titos-browser-url` và bỏ `LaunchApp("browser")`.
  - Xóa nhánh `"browser" => ("Browser", "globe")` trong `apps/home/src/view/home/apps.rs` (hoặc giữ ẩn khi không còn `browser.sh`).
- [x] **Settings (`apps/settings/src/app.rs`):**
  - Xóa dòng `("Browser", "globe", "/mnt/us/browser", "/mnt/us/browser/data")` trong `APPS`.
  - Gỡ `sys::du("/mnt/us/browser")` khỏi `storage()`.
- [x] **System & Build (`system/apps/browser.sh`, `mise.toml`):**
  - Xóa `system/apps/browser.sh`.
  - Xóa task `[tasks."kindle:browser-install"]` và biến `BROWSER_VERSION` trong `mise.toml`.
  - Khi deploy lên máy test, xóa `/mnt/us/browser` (và kiểm tra xóa `/var/local/titos/apps/browser.sh` nếu deploy cũ còn sót).

### 4.3. Đã làm (2026-12-08)

- **Tải trang** (`apps/home/src/web.rs`): `fetch_page(url)` tải HTML bằng `curl` của máy (link Google News được resolve như `feeds::fetch_article`), bỏ script/iframe/video, mở `<noscript>`, chọn ảnh từ `data-src`/`srcset`, tải CSS + ảnh + ảnh trong CSS (`url(…)`) song song (tối đa 40 file + 30 ảnh CSS, 2 MB/file, 8 MB/trang), `<a href>` thành URL tuyệt đối. Cache ở `/var/tmp/titos-web/` (không đụng `/var/local`), giữ 10 trang / 40 MB, trang mở lại trong 30 phút không tải lại. `reader_page(url)` trả bài đọc sạch (thêm `dom_smoothie`, MIT, dùng chung `html5ever` với Blitz; `readable.rs` làm fallback).
- **Làm gọn trang:** bỏ khối quảng cáo rỗng (`id`/`class` kiểu `ad`, `adm`, `qc`, `leaderboard`, `adsbygoogle`… mà gần như không có chữ), `position: fixed/sticky` → `static`, và `FIT_STYLE` ép trang vừa màn hình (`max-width: 100%`; `min-width` rộng kiểu màn máy tính bị `fit_css` bỏ vì `min-width` thắng `max-width` — xem 4.5).
- **Reader:** `Event::OpenUrl(url, WebMode)` tải trên luồng riêng ("Loading page…", "No connection.", "Can't open the page: …"), mỗi trang là một Reader mới trên history của app nên `Back` quay về trang trước. `More` có `Full page` / `Reader view`. Trên trang web, link chỉ được mở ở phần giữa trang: hai cột bên luôn lật trang, dải trên/dưới (1/8 chiều cao) luôn hiện/ẩn thanh công cụ.
- **Feeds:** menu bài: `Full page` thay `Open in Browser`; ghi chú bài chỉ có tóm tắt chỉ tới `Full page`.
- **Gỡ:** `system/apps/browser.sh`, `BROWSER_VERSION`, `kindle:browser-install`, tile `Browser`, dòng Browser trong Settings. `titos:deploy` xóa `apps/browser.sh` cũ trên máy; `mise run kindle:browser-uninstall` xóa `/mnt/us/browser` (đã chạy trên máy test).
- **Kiểm chứng trên Kindle (tap qua SSH, Tuổi Trẻ):** `Full page` (12–25 trang, có CSS/ảnh), link, `Back`, `Reader view`, Dark mode (bật/tắt), xoay ngang/dọc (dàn lại trang), offline ("No connection."). `cargo test` cả workspace qua; `cargo tree -p calculator` không có `document`/`dom_smoothie`; `titos` armhf 21.3 → 22.2 MB.
- **Còn lại:** ngủ/thức bằng nút nguồn chưa kiểm (`powerd_test -p` qua SSH không làm máy ngủ khi cắm cáp); sau khi xoay, nhãn số trang ở thanh dưới có lúc còn số cũ tới lần lật kế.

### 4.4. Rà soát tốc độ và cách hiển thị (2026-12-08, chiều)

Đo trên Oasis 3 (Wi-Fi ~1 MB/s, bắt tay TLS ~0,2 s), bài Tuổi Trẻ: trước đây ~10 s tải + 1,6–1,8 s dàn trang (20 s nếu Feeds đang tải trước bài); **giờ ~5 s từ lúc bấm `Full page` tới lúc hiện trang** (HTML 0,5 s, làm gọn 0,6 s, 28 file/846 KB 2,4 s, dàn trang 0,55 s). `info.log` ghi từng bước (`Web page: … made fit by … files by …`).

Chậm vì:
- **CSS của cả site** (Tuổi Trẻ: một file 1,4 MB cho mọi trang) — Stylo đọc hết. `prune_css` bỏ luật mà trang không thể khớp (class/id không có trong trang; phần trong `:not(…)`, `[…]` không tính), `@media print`, `@keyframes`, `@font-face`: 1,4 MB → 240 KB, dàn trang nhanh gấp ~2,5 lần.
- **Ảnh nền CSS raster** — Titos không vẽ chúng (`document::blitz::resources` thay bằng SVG rỗng), vậy mà tải tới 30 file/trang (có file 750 KB). Giờ chỉ tải SVG từ CSS (`raster_url`).
- **Một `curl` mỗi file**, mỗi file một lần bắt tay TLS. Giờ một `curl --parallel` (`curl_all`, URL đưa qua `-K -`) cho cả lượt, giữ kết nối tới cùng host.
- **Bộ chặn quảng cáo** chạy ~570 selector từng nhóm 64 (nhóm lỗi thì từng cái một). Giờ lọc trước bằng `selectors_may_match` + `Matcher::new`, rồi khớp một lượt: 20 → 6 ms trên PC.

Xấu vì:
- **Ảnh trong suốt (logo SVG, PNG có alpha) thành khối trắng**: `Chapter::render` dán ảnh đã trộn sẵn với nền trắng. Giờ `Image::pixmap_alpha` giữ độ trong và `blit` trộn với nền thật.
- **Ảnh lệch chỗ** khi trang căn bằng `left: 50%; transform: translateX(-50%)` (VnExpress): khung ảnh giờ tính cả transform (`transformed`).
- **Trang trắng giữa bài**: hộp cao `100vh` (cột chia sẻ “sticky”) = cả trang trên giấy → `height: auto`; hộp rỗng (chỗ quảng cáo, phần script chưa chạy) bị bỏ (`remove_empty`).
- **Cột bị ép một chữ mỗi dòng**: bố cục desktop trên màn ~340 px CSS. `width` < 50 % hay `calc(100% - Npx)` → `auto`, `display: grid` → `block`, `column-count` → `auto`, `flex-basis: auto` (đoạn chữ cạnh ảnh xuống dòng dưới ảnh).
- **Giãn dòng của Reader ép lên mọi phần tử** đẩy chữ ra khỏi nút, menu, banner. Trang web có `<meta name="titos-layout" content="web">`: giãn dòng chỉ áp cho `p`, `dd`, `blockquote` (`style::user_style_sheet(cfg, web)`).
- Nút, ô nhập, `[role=button]` không có `href`, `[hidden]` bị bỏ (không có script/form thì vô dụng); `<picture>` thành `<img>` bên trong.

Khác: cache `/var/tmp/titos-web` giới hạn 16 MB (trước 40 MB) — `/var` là tmpfs 64 MB dùng chung, `titos:deploy` cũng tạm chép vào đó và đã hỏng vì “No space left on device” khi cache đầy. Xem trang ra PNG trên PC: `TITOS_PAGE=…/index.html TITOS_OUT=… cargo test --release -p document --test book render_page -- --ignored --nocapture` (tải trang bằng `web::tests::live`).

### 4.5. Trang web không còn mặc áo của sách (2026-12-08, tối)

Từ góp ý của partner (đối chiếu với code, xem trước/sau bằng `render_page`):
- **User-Agent:** chữ `Kindle` làm báo VN trả bản desktop (Tuổi Trẻ HTML 293 KB, VnExpress/Thanh Niên khác hẳn). Giờ là UA Chrome Android rút gọn (`Android 10; K`) + `Sec-CH-UA-Mobile: ?1`: Tuổi Trẻ còn HTML 134 KB, file kèm 1,4 MB → 308 KB. (Curl của Kindle 7.86/OpenSSL 1.0.2q **không có HTTP/2**: đừng thêm `--http2`, curl sẽ báo lỗi.)
- **Khổ trang:** `style::scale(cfg, web)` — trên trang web, 1 px CSS = `dpi/96 × 0,8 ×` (cỡ chữ Reader / 11 pt): Oasis ≈ 2,5 → trang ~480 px CSS (trước 344 px, hẹp hơn mọi điện thoại), không hẹp hơn 320 px; cỡ chữ trong `Aa` thành mức zoom của trang. `style::margin(cfg, web)`: lề tối đa 3 mm.
- **Kiểu chữ của trang:** với `web`, `user_style_sheet` chỉ còn mặc định của trình duyệt (`sans-serif`, monospace cho code, ảnh không rộng quá khung) — không ép font, cỡ chữ gốc, giãn dòng, căn lề, `float: none`; `adjust_book_css` (căn lề, `px` → `rem`) không chạy cho CSS của trang (`BookFiles::align` = None); không gạch nối.
- **`FIT_STYLE` nhẹ hơn:** bỏ `flex-wrap: wrap !important`, `flex-basis: auto !important`, `min-width: 0 !important` và `height: auto` của SVG. Hàng flex giữ như trên điện thoại (menu cuộn ngang hiện phần vừa màn; ép xuống dòng thì hàng cao cố định như menu VnExpress mất dòng hai, còn `min-width: 0` làm các mục co lại chồng chữ). `min-width` > 360 px trong CSS → `0` (`fit_css`, `WIDE_PX`).

### 4.6. Ảnh vẽ theo thứ tự sơn của Blitz (2026-12-08, tối)

Trước đây mọi `<img>` được dán lên trang **sau khi** Blitz vẽ xong (`Chapter::render`), bỏ qua `overflow: hidden` (logo trong dropdown `height: 0` đè lên footer), `z-index` (chữ nằm trên ảnh bị ảnh che), `opacity`, `object-fit`; ảnh nền CSS raster không vẽ được.
- **Placeholder mang dấu** (`resources::Placeholders`): `BookFiles` vẫn trả SVG cùng cỡ (dàn trang chỉ đọc header ảnh), nhưng trong đó là một `<rect>` có màu = số thứ tự ảnh, `fill-opacity` 254/255. Blitz vẽ SVG đó như mọi `<img>`/`background-image` SVG — đúng thứ tự, clip, transform, opacity, `object-fit`/`object-position`, `background-size/position`.
- **`GrayScene::fill`** gặp màu placeholder thì vẽ ảnh thật vào đúng khung đó (`paint::Pictures`, `paint::blit`, cắt theo clip đang có, nhân opacity của layer). Ảnh lớn hơn 4 màn hình thì bỏ.
- **Giải mã đúng kích thước khung** (`Image::pixmap_alpha_sized`); ảnh xám có alpha đi đường số nguyên (`fast_image_resize` `U8x2`; RGBA mà alpha toàn 255 thì thành 1 kênh). Cache ảnh đã giải mã theo dung lượng (12 MB, LRU) thay vì 4 ảnh.
- Chỉ `<image>` trong SVG inline (bìa EPUB) còn dán sau như cũ.
- `web.rs` tải cả ảnh nền CSS raster (bỏ `raster_url`), vẫn trong `MAX_CSS_PICTURES` và ngân sách 8 MB: Tuổi Trẻ thêm 3–4 file, lượt tải thứ hai lâu hơn ~0,5 s trên Kindle.
- Chưa: `border-radius` vẫn cắt theo hình chữ nhật; ảnh nền `repeat` chỉ vẽ một lần (Blitz cũng vậy với SVG).

Chưa làm: ảnh lớn vẫn tải nguyên (chưa thu nhỏ/xám hóa khi lưu); đầu trang vẫn là menu của site (giữ nguyên `nav` vì link vẫn bấm được); hộp bị cắt ngang giữa hai trang.

---

## 5. Phương án 2 (Mở rộng về sau — Hướng nặng): Tự dựng Browser trên `blitz-dom` + `parley`

Chỉ triển khai nếu sau Phương án 1 vẫn phát sinh nhu cầu duyệt web tự do ngoài Feeds: tự gõ URL, tìm kiếm, submit form đăng nhập, giữ phiên cookie.

### 5.1. Các mảnh ghép open-source sạch license để ráp lại

| Thành phần | Crate / Repo tham khảo | License | Lý do chọn cho Titos |
|---|---|---|---|
| **Khung trình duyệt mẫu** | `DioxusLabs/blitz` (`examples/browser`, `blitz-traits::navigation::NavigationProvider`, `blitz-net`) | `MIT` / `Apache-2.0` | Khớp phiên bản `0.3.0-beta.4` đang dùng; tham khảo chuẩn cách nối click `<a>`, history stack, submit form với `blitz-dom`. |
| **HTTP + TLS + Gzip + Cookie** | `ureq` v3 (`features = ["rustls", "gzip", "cookies"]`) + `cookie_store` | `MIT` / `Apache-2.0` | Blocking I/O thuần, **không kéo `tokio`**, giữ binary nhỏ hơn `reqwest` rất nhiều — phù hợp phân vùng 232 MB của `/var/local`. |
| **URL & Form** | `url` + `form_urlencoded` | `MIT` / `Apache-2.0` | Resolve relative URL (`base_url`), mã hóa query/body cho `<form method="GET\|POST">`. |
| **Nhập liệu (URL bar & `<input>`)** | `parley::editing::PlainEditor` (đã có `parley = "=0.12.0"`) + `crates/ui/src/kbd.rs` | `MIT` / `Apache-2.0` + nội bộ | Nối phím từ `Kbd` (`Mode` `/.`, Telex) vào `PlainEditorDriver` để xử lý con trỏ, selection và wrap text. |
| **Phân trang nâng cao** | `fulgur` | `MIT` / `Apache-2.0` | Dàn HTML/CSS theo trang trên Blitz (đã ghi chú tham khảo trong `docs/restructure.md`). |
| **JavaScript nhẹ** | `rquickjs` | `MIT` | **Để ngoài phạm vi v1.** Không nhúng JS ở bản đầu để bảo toàn RAM 512 MB và dung lượng `/var/local`. |

### 5.2. Định hướng kiến trúc

- Đặt view/mode Browser **ngay trong `apps/home`** (mở từ menu Applications hoặc từ Feeds) để dùng chung `crates/document`, tránh nhân đôi engine Blitz/Parley sang một binary mới.
- Nếu muốn mở từ menu Applications như app riêng mà không nhân đôi binary, dùng cờ CLI (ví dụ `--browser [url]`) hoặc cơ chế hand-off nhẹ trỏ vào binary `titos` thay vì link `document` vào `apps/multicall`.

---

## 6. Kiểm chứng & Tiêu chí hoàn thành

Sau khi hoàn thành (đặc biệt với Phương án 1), bắt buộc xác nhận đủ các mục sau:

1. **Build & Phụ thuộc:**
   - Chạy `cargo test` toàn workspace không lỗi.
   - Kiểm tra `cargo tree -p calculator` xác nhận các app nhẹ trong `apps/multicall` **không** kéo thêm `document`, `ureq`, hay `dom_smoothie`.
   - Build bản release cho Kindle (`cargo-zigbuild` / `mise`) và kiểm tra kích thước binary cũng như dung lượng trống trên `/var/local` (232 MB).
2. **Test trên `titos-emulator` và Kindle Oasis 3 thật:**
   - Feeds → chạm bài mở `Reader view` mượt, chuyển sang `Full page` tải được trang đầy đủ (kể cả ảnh/CSS).
   - Tap link ngoài trong trang web mở được trang mới và `Back` quay về được trang trước.
   - Trường hợp offline hoặc feed chỉ có summary: hiển thị thông báo rõ ràng, không crash, không kẹt UI.
   - Kiểm tra Dark mode, xoay màn hình (portrait/landscape), sleep/wake bằng nút nguồn khi đang mở trang.
   - Mở menu Applications: không còn tile `Browser` lỗi; mở `Settings → Storage`: không còn dòng/dung lượng `/mnt/us/browser`.
