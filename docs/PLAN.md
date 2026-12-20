# Kindle Oasis 3 – Custom Rust

Máy: Kindle Oasis 3 (10th gen), firmware 5.18.2, đã jailbreak.

## Quyết định đã chốt
- **Ngôn ngữ:** Rust, build static musl: `armv7-unknown-linux-musleabihf` (cargo-zigbuild hoặc cross).
  Riêng Titos build glibc armhf (`arm-unknown-linux-gnueabihf`, glibc 2.19 qua Zig), vì dùng lại thư viện FreeType/HarfBuzz dựng sẵn của Plato.
- **Công cụ:** quản lý bằng **mise** (`mise.toml` ở gốc). Gồm toolchain (Rust, Zig, cargo-zigbuild, patchelf, shellcheck) và các task build/test/deploy.
- **Tắt service Amazon** bằng script hoặc upstart job **có thể đảo ngược**. Không xóa hay sửa file hệ thống.
  - Lối thoát: có file `/mnt/us/DISABLE_LAUNCHER` thì không làm gì cả.
  - Giữ lại: `powerd`, `lipc-daemon` (pin, sleep, IPC).
  - Tắt: `lab126_gui`/framework, `otaupd`, `phd`, `todo`, `tmd`…
- **Launcher riêng**, app chạy thành process con, mô tả bằng `/mnt/us/apps/<tên>/app.toml`.
  Launcher nhả framebuffer và input cho app, lấy lại khi app thoát.
- **Trình đọc Amazon:** không tách ra được (nằm trong framework Java, cần appmgrd, ccat, DRM).
  → Launcher có **chế độ chuyển**: stop launcher → `start lab126_gui` → mở sách qua `appmgrd` → quay về.
- **Trình đọc chính: Titos** (fork của Plato, chỉ đọc EPUB, thư mục `titos/`, nhánh `titos`). Port từ Kobo sang Kindle và chạy như **một app riêng** (không dùng làm launcher). Chi tiết ở `docs/titos/KINDLE.md`.
  - Cần làm lại: backend mxcfb/FBInk, input evdev (nút lật trang, xoay), đèn nền/pin, cross-compile MuPDF.
  - Giấy phép AGPL-3.0: phân phối bản fork thì phải công bố mã nguồn.

## Trạng thái máy (2026-12-04)
- Boot: UI Amazon lên (~40 giây) → `emergency.sh` → Titos, UI Amazon tắt. Có `/mnt/us/DISABLE_LAUNCHER` thì ở lại UI Amazon.
- Titos ở `/var/local/titos`; sách chỉ EPUB ở `/mnt/us/documents` (toàn bộ MOBI/AZW3 cũ đã xóa khỏi máy, bản sao ở `backup/user-data-2026-12-03`).
- Chuyển qua lại: Titos → menu **Amazon UI**; UI Amazon → gõ `;kpm launch titos` vào ô tìm kiếm.
- Cài lại script lên máy: `mise run kindle:install`; Titos: `mise run titos:deploy`.

## Lộ trình (làm tuần tự, xong bước trước mới sang bước sau)

> **Rà lại 2026-12-10.** Hướng làm đã đổi so với các Bước 2–3 dưới đây: không có launcher riêng
> viết từ FBInk. Titos kiêm luôn launcher: Home có menu Applications, `system/titos.sh` chạy app
> (`/var/local/titos/apps/<app>.sh`) rồi mở lại Titos, app mở nhau qua hand-off
> (`docs/app-kit.md` mục 5). Lớp nền Rust là các crate `graphics`, `platform`, `ui` (một workspace,
> `docs/restructure.md`). Các mục bị hướng mới thay thế được đánh dấu *(thay thế)*. Việc còn mở
> của Reader nằm ở `docs/reader-redesign.md` mục 3, của hạ tầng ở `docs/restructure.md` pha 3–4.

### Bước 0 – Jailbreak và chuẩn bị máy (chi tiết: `docs/00-jailbreak.md`) ✅ xong 2026-12-03
- [x] Airplane mode, kiểm tra firmware (5.18.2)
- [x] Làm đầy bộ nhớ (Filler) để chặn auto-update trong lúc phải bật Wi‑Fi
- [x] Chạy **SpiderCat**
- [x] KPM + Jobman: update đã bị chặn (`otaupd`/`otav3` → `.bck`), SSH qua USB bằng mật khẩu (không dùng key)
- [x] Xóa filler; sách đã backup ở `backup/user-data-2026-12-03` (MOBI/AZW3, đã xóa khỏi máy ngày 2026-12-04)
- [x] Reboot vẫn còn jailbreak (KPM + Jobman vẫn chạy)

### Bước 1 – Khảo sát và tắt service Amazon (thủ công, chưa tự chạy khi boot)
- [x] Liệt kê service (`initctl list`), đo RAM (`free`, VmRSS): `docs/device/survey-2026-12-03.txt`
- [x] Xác định service nào giữ, service nào tắt, có nguồn cho từng quyết định: `docs/services.md`
  (KOReader, PrimitiveOS – đúng KOA3 5.18.2, Aristotle – fork Plato)
- [x] Viết script `custom-mode on|off` + `kaf-holder.lua` (giữ `frameworkStarted` để nút nguồn sleep được)
- [x] Chạy `survey` mới để có `start on`/`stop on` trên máy mình: khớp với ghi chép của PrimitiveOS
- [x] Test `on 300` → `status` → `off`: RAM khả dụng 199 → 379 MB, thư viện lên lại bình thường (2026-12-04)
- [x] Nút nguồn sleep/wake ở custom mode (nhờ `kaf-holder.lua`), Wi‑Fi/SSH còn sau wake
- [x] Test thêm ở custom mode: suspend sâu, sạc, đèn nền, rút/cắm USB. Đã thử dần sau đó: ngủ khi cắm cáp SSH (`readyToSuspend` + `deferSuspend`, 2026-12-10), giới hạn sạc (`max77796-charger/charging`, 2026-12-10), đo hao pin khi ngủ (`battery.log`). **Còn:** drive mode thật
- [x] Scriptlet `documents/Titos.sh`: tách bằng `setsid` rồi thoát ngay (cách của Jobman), nên appmgrd không kẹt (2026-12-04)
- [x] Dọn `/mnt/us` (2026-12-05): launcher nằm ở `Applications/<Tên>/<id>.sh` (Titos, Notes, Calculator, Jobman), không còn `.sh` trong `documents/`; sách ở `documents/books/`. Mở từ UI Amazon bằng `;kpm launch <id>`: `system/kpm-app.sh` đăng ký mỗi launcher thành gói kpm `local` (một dòng trong `kpm.db` + `kmc/kpm/packages/<id>/launch.sh`). Jobman: chỉ dời launcher, `/mnt/us/jobman/` phải giữ nguyên vì binary ghi cứng đường dẫn; `kmc/kpm/packages/jobman/launch.sh` đã sửa trỏ sang `Applications/Jobman` (`kpm install/upgrade jobman` sẽ ghi đè lại). `documents/Downloads` và `dictionaries` do UI Amazon tự tạo lại, để trống
- [x] Tắt thêm `STOP_TRY` (TTS, Bluetooth, âm thanh, Alexa/minerva, ace*, phd), xem `docs/services.md` mục 3 (2026-12-04)
- [x] *(thay thế)* Đọc kỹ mã PrimitiveOS (`supervisor.sh`, `kl-launcher/src/power.rs`) và Aristotle (`aristotle-hal`) trước Bước 2–3
- [x] Test sau khi tắt: sleep/wake, sạc pin, USB, đèn nền, Wi-Fi bật/tắt qua lipc (dùng hằng ngày ở custom mode từ 2026-12-05)
- **Xong khi:** bật/tắt qua lại nhiều lần không lỗi, đo được RAM tiết kiệm được

### Bước 2 – Toolchain và lớp nền Rust
- [x] Cargo workspace, cross-compile, script deploy qua SSH (dùng chung `mise.toml`: Zig + cargo-zigbuild): một workspace từ 2026-12-06
- [x] *(thay thế)* Display: không dùng FBInk; backend mxcfb riêng `crates/platform/src/kindle_fb` (refresh từng vùng, waveform Gui/Fast/Full)
- [x] Input: evdev (touch multi-touch protocol B, nút lật trang, gia tốc kế) trong `crates/platform`
- [x] Hệ thống: pin, đèn nền, Wi-Fi qua lipc (`crates/platform`, `crates/ui`)
- [x] *(thay thế)* Demo: bỏ, các app thật (Notes, Calculator…) chạy trên lớp nền này
- **Xong khi:** demo chạy mượt trên máy ở custom mode

### Bước 3 – Launcher
- [x] *(thay thế)* Lưới app: menu Applications trong Home của Titos. Manifest `app.toml` mỗi app **chưa làm** (`docs/restructure.md` 3.1)
- [x] Chạy app con: Titos thoát, `titos.sh` chạy app rồi mở lại Titos (không giữ Titos chạy nền: đã cân nhắc và bỏ 2026-12-06, mở lại ≈1,4 s)
- [x] Thanh trạng thái (pin, giờ, Wi-Fi, SSH), Quick Panel chung cho mọi app, xử lý sleep/wake
- **Xong khi:** mở và thoát app thử nghiệm ổn định

### Bước 4 – Chế độ chuyển sang UI Amazon
- [x] Tạm thời không qua launcher: menu **Amazon UI** trong Titos → `titos.sh` chạy `custom-mode off`. Từ UI Amazon gõ `;kpm launch titos` vào ô tìm kiếm để quay lại (2026-12-04; trước 2026-12-05 là scriptlet trong thư viện)
- [ ] *(chưa làm)* Nút "Thư viện Amazon": stop launcher → start framework → mở sách qua appmgrd
- [x] Cách quay về: `;kpm launch titos` từ ô tìm kiếm của UI Amazon
- **Xong khi:** đọc được sách Amazon rồi quay lại launcher không cần reboot

### Bước 5 – Port Plato → Titos
- [x] Quản lý toolchain/task bằng mise (`mise.toml`), cross-compile bằng Zig + cargo-zigbuild
- [x] Dùng lại lib armhf dựng sẵn của Plato 0.9.45, build và đóng gói được (2026-12-03)
- [x] Thu gọn Titos: chỉ đọc EPUB, chỉ chạy trên Kindle, bỏ MuPDF (ảnh/SVG giải mã bằng Rust), bỏ app phụ (2026-12-03)
- [x] Fork và đổi tên thành Titos (2026-12-03)
- [x] **Chế độ USB cho Titos**: Titos chạy từ `/var/local/titos`, nghe `userstoreUnAvailable` của `volumd` → lưu rồi thoát, `titos.sh` chờ `/mnt/us` về rồi mở lại. **Chưa thử drive mode thật** (`docs/titos/KINDLE.md` mục 5)
- [x] Cảm biến ánh sáng KOA3: 2 chip MAX44009, đọc `alsLux` qua lipc (`KindleLightSensor`). Titos tắt `flAuto` khi chạy, bật lại khi thoát (2026-12-03). Còn phải thử trên máy
- [x] Viết backend display (Zelda), input, đèn nền, pin và sleep qua powerd cho Kindle. đã compile và pass unit test, **chưa test trên máy**. Checklist ở `docs/titos/KINDLE.md`
- [x] *(thay thế)* Đóng gói thành app trong launcher: Titos chính là launcher
- **Xong khi:** đọc EPUB trơn tru, lật trang bằng nút

### Bước 6 – (bỏ 2026-12-04: Google Drive sync, không làm trong giai đoạn này)

### Bước 7 – Tự chạy khi boot (vào Titos, chưa có launcher)
- [x] Không cần sửa rootfs: `/mnt/us/emergency.sh` (hook có sẵn của KMC, chạy khi `framework_ready`) mở Titos sau 20 giây; Titos tự `custom-mode on`. Lối thoát `/mnt/us/DISABLE_LAUNCHER` (2026-12-04)
- [ ] Test lối thoát nhiều lần trước khi dùng hằng ngày
- **Xong khi:** boot thẳng vào launcher, tạo file lối thoát là về UI Amazon

### Bước 8 – App thêm (tùy chọn)
- [x] **Notes** (`notes/`, 2026-12-04): chương trình riêng, dùng lại titos-core (màn hình, cảm ứng, bàn phím ảo). Ghi chú là file Markdown ở `/var/local/notes/data` (trước 2026-12-06 ở `/mnt/us/notes`, `notes.sh` tự chuyển sang ở lần chạy đầu); xóa vào `.trash/` (không còn lưu trữ `.archive/`), ghim ghi trong `.pinned`, nhãn là các `#từ` trong ghi chú. Giao diện (thiết kế lại 2026-12-04 cho khớp Titos): status bar và header như Home của Titos, nút Home ở góc trái để thoát, thẻ 2 cột (ghim lên đầu), hàng lọc All/Checklists/#nhãn, tìm kiếm (không dấu), nút thùng rác ở header (số ghi chú trong đó), nhấn giữ thẻ để ghim/xóa. Trình soạn có định dạng (tiêu đề, B/I/S, danh sách, checklist) và bàn phím riêng; đã bỏ tab, nhãn, sắp xếp và dòng "Google Keep" giả. Xem Markdown (checklist chạm để tick), gõ Telex. Cài ở `/var/local/notes`, mở bằng `;kpm launch notes` (UI Amazon) hoặc `mise run notes:run`; thoát thì về UI Amazon (hoặc Titos nếu Titos đang chạy lúc mở). Từ 2026-12-06 Notes là app riêng, không thuộc Titos: đã bỏ tab Notes ở thanh dưới của Titos (giờ là Application · Home · Feed; Tools thành thư mục trong Applications, mũi tên ở header quay lại Applications) và `system/apps/notes.sh`; vẫn build trên thư viện titos-core. Chế độ "Notes" cũ của Home Titos (sách có ghi chú) đã bỏ, ghi chú trong sách giờ nằm ở Highlights. Đã thử trên emulator và trên máy (gõ, Telex, lưu, xem, thoát về Titos)
- [x] Notes: trình soạn (2026-12-10): **Undo/Redo** ở cuối thanh định dạng (gõ liền hay xóa liền là một bước, tới khi dừng 1,5 s hoặc dời con trỏ; tối đa 200 bước, theo từng lần mở ghi chú). **Chọn chữ**: nhấn giữ một từ để chọn, kéo ngón tay để nới theo từng từ, nhấc tay thì hiện menu Cut/Copy/Paste/Select all; nhấn giữ chỗ trống dưới chữ: Paste/Select all. Có chọn thì gõ thay chữ đã chọn, ⌫ xóa nó, ‹ › đi về hai đầu, B/I/S bọc nó trong dấu Markdown; chạm chỗ khác bỏ chọn. Clipboard là `clipboard.txt` cạnh `notes.prefs` (còn sau khi Notes thoát). **Xoay ngang**: Notes là app đầu tiên xoay ngang (`View::might_rotate` = true); bộ khung app (`ui::app`) đổi cỡ màn hình rồi gọi `resize`, chỉ khi Titos không khóa xoay (`reading.rotation-lock` không đặt; `"portrait"` chỉ cho lật ngược); thẻ thành 3 cột; thoát khi đang ngang thì trả màn hình về dọc. `mise run notes:smoke` (`tools/notes-smoke.py`, chạy trước mỗi `notes:deploy`): thẻ, ghi chú mới gõ Telex, chọn chữ, Copy/Paste, Undo/Redo, xoay ngang, thùng rác
- [x] Notes: thử trên máy (2026-12-10): giao diện thẻ, chọn chữ bằng nhấn giữ + kéo, Cut rồi Undo, sleep/wake (lưu khi ngủ, vẽ lại đủ khi thức), thoát về Titos
- [ ] Notes: xoay ngang trên máy (cần bỏ khóa xoay của Titos rồi xoay máy; trên máy đang `rotation-lock = "current"`), USB drive mode (cần Wi-Fi SSH bật, vì cắm drive mode thì mất SSH qua USB; ghi chú giờ ở `/var/local` nên drive mode chỉ làm Notes lưu, thoát rồi mở lại)
- [ ] Notes: đồng bộ Google Keep (chưa làm)
- [x] **Máy tính** (`calculator/`, 2026-12-05): chương trình riêng như Notes (titos-core), tính bằng [meval](https://github.com/rekka/meval-rs). Bàn phím 6×5: sin/cos/tan/ln/log, √, x², xʸ, ngoặc, π, `ans`; nhấn giữ sin/cos/tan → asin/acos/atan, ln → eˣ, π → e, xʸ → n!, ⌫ → AC. Tự thêm dấu × bị bỏ (`2π`, `3(4+5)`) và tự đóng ngoặc; giá trị hiện xám ngay khi gõ, `=` mới ghi vào lịch sử (chạm dòng lịch sử để chèn kết quả). DEG/RAD ở header, thùng rác xóa lịch sử. Lịch sử và đơn vị góc lưu ở `/var/local/calculator`. Mở từ menu Applications của Titos (`system/apps/calculator.sh`), `;kpm launch calculator` hoặc `mise run calculator:run`. Đã thử trên emulator và trên máy (gõ, lịch sử, thoát về Titos)
- [x] **Feeds (RSS/Atom)** trong Home của Titos (2026-12-04): thay ô Search ở thanh dưới. Tab Today (24 giờ qua)/Unread/Saved/Categories, bài nhóm theo ngày: chấm chưa đọc, nguồn, thời gian, tiêu đề, tóm tắt, ảnh thu nhỏ xám. Nguồn mặc định tiếng Việt: Google News (Tin nổi bật, Công nghệ, Kinh doanh, Thế giới; hiện tên báo gốc), VnExpress, Tuổi Trẻ, Thanh Niên, Dân trí, VnExpress Số hóa, GenK, Tinh tế. Tải bằng `curl` của máy (mỗi site một luồng, tránh Google trả 429) (`crates/core/src/feeds.rs`), dữ liệu ở `/var/local/titos/feeds/` (`feeds.toml` sửa tay được, `items.json`, `thumbs/`, `articles/`). Mỗi feed giữ 40 bài mới nhất, bài bị bỏ thì xóa luôn ảnh/bài tải về, bài đã Save giữ mãi: đo trên máy 2026-12-06 khoảng 13 MB cho 13 feed, mỗi feed thêm khoảng 1 MB (ảnh PNG 27 KB, nén 16 mức xám sẽ còn 9 KB nếu cần chỗ). Chạm bài → mở trong Reader (bỏ ảnh); nhấn giữ → Save, Mark as Read/Unread, Full page (Reader tự tải trang gốc kèm CSS/ảnh, thay Primitive Browser; xem `docs/browser-replacement.md`); nút ⋮ → Mark All as Read, Add Feed (URL), Remove Feed; tìm kiếm không dấu. Tìm sách chuyển vào menu Tools → Search Books. Đã thử trên emulator và trên máy (offline và có Wi‑Fi)
  - Đọc toàn văn (2026-12-04): chạm bài → tải trang gốc, trích phần thân bài (`crates/core/src/readable.rs`, có sẵn class của VnExpress/Tuổi Trẻ/Thanh Niên/Dân trí/GenK/Tinh tế, còn lại chấm điểm theo đoạn văn), lưu ở `feeds/articles/` (tải trước sau mỗi lần cập nhật để đọc offline). Lỗi/offline thì mở phần tóm tắt của feed kèm ghi chú. Link Google News: lấy chữ ký trong trang của link rồi gọi `batchexecute` (endpoint mà script của Google gọi) để ra URL bài gốc. Bỏ rác trong thân bài: hộp tin liên quan (`type="RelatedOneNews"`…), dòng chỉ có link, "Xem thêm/Link bài gốc/Copy link", URL trần; cache có số phiên bản (`ARTICLES_VERSION`) để tải lại khi bộ lọc tốt hơn. Kéo xuống ở trang đầu danh sách = tải bài mới. Sửa giờ `+07` của GenK (trước bị hiểu là UTC, bài nhảy lên đầu)
- [x] Feeds: thử trên máy khi có Wi‑Fi: tải 4 nguồn (101 bài), ảnh thu nhỏ, mở bài, đánh dấu đã đọc (2026-12-04)
- [x] *(thay thế)* Feeds: Open in Browser đã thay bằng Full page trong Reader (`docs/browser-replacement.md`); icon Wi‑Fi đọc trạng thái `wlan0` (ba trạng thái, `docs/app-kit.md`)
- [x] **Explain bằng AI** trong Reader của Titos (2026-12-04): bôi đen (nhấn giữ một từ, kéo để chọn thêm) → menu **Explain** → popup ở nửa màn hình đối diện. Gửi kèm câu chứa phần bôi đen (tối đa 40 từ mỗi bên, trong trang hiện tại) để AI giải nghĩa theo ngữ cảnh; ≤ 4 từ thì giải nghĩa như từ điển (IPA, từ loại, nghĩa ở đây, thành ngữ/phrasal verb), dài hơn thì dịch và nêu tối đa 3 chỗ khó. Gọi Claude API (`claude-haiku-5-5`, effort low) bằng `curl` ở luồng nền (`crates/core/src/ai.rs`), popup ở `view/explain.rs`; chạm trong popup xem trang tiếp, chạm ngoài hoặc lật trang thì đóng; câu đã hỏi được nhớ trong lúc chạy. Cấu hình `/var/local/titos/ai.toml`: `api-key`, tuỳ chọn `model`, `api-url`. Đã thử trên emulator (server giả và API thật: nhận ra thành ngữ khi chỉ bôi đen một phần), đã deploy lên máy và có key (2026-12-04), Kindle gọi được API qua HTTPS; **chưa bấm thử Explain trên máy**
- [x] **Sửa cảm ứng KOA3** (2026-12-04): màn hình gửi multi-touch protocol B thật (mã ngón tay chỉ ở khung đầu và `-1` khi nhấc), còn bộ đọc của Plato (viết cho Kobo) coi khung không có mã là nhấc tay, nên mọi lần chạm thành chạm nhanh: không giữ, kéo bôi đen hay vuốt được. `input.rs` giờ nhớ trạng thái theo slot; test dựng từ sự kiện ghi trên máy. `tools/tap` thêm `hold` và `drag`. Đã deploy, giữ để chọn chữ đã chạy bằng tay thật
- [ ] Explain: bấm thử trên máy. Từ điển offline đã có (StarDict trong `/mnt/us/dictionaries`, 2026-12-08); lưu từ đã tra: có "+ Flashcard" và "Send to Notes"
- [x] **AI assistant và Browser trong Settings** (2026-12-08): System → **AI assistant**: chọn nhà cung cấp AI cho Explain (Anthropic, OpenAI, Gemini, OpenRouter, server OpenAI-compatible tự đặt), sửa API key/model, nút **Test**, xoá key. `ai.toml` dạng mới (`provider` + bảng theo nhà cung cấp, quyền 600; bản cũ `api-key` ở đầu tệp vẫn đọc được như Anthropic), code chung ở `crates/ui/src/ai.rs`; key gửi cho `curl` qua `-K -` (không lộ trên `ps`). Dán key từ điện thoại: mục "AI API key" trong trang Wi‑Fi Transfer (`POST /api/ai`, sau PIN, không bao giờ trả key về). Mục **Browser** ở trang chính Settings: **chặn quảng cáo** trong trang web (Full page), bật/tắt và nút **Update filter lists** (EasyList + ABPVN, ~78k luật → `adblock.json` ~2,2 MB trong `/var/local/titos`); không tải ảnh/CSS của server quảng cáo, bỏ phần tử theo luật `##` (`crates/ui/src/adblock.rs`, áp ở `web.rs`). Đã thử trên emulator và trang thật (Dân trí, The Verge); **chưa thử trên máy**
- [x] **Cards (flashcard)** (2026-12-05): từng cài bản release của [Primitive Cards](https://github.com/PrimitiveOS/kindle-primitive-cards) 0.1.3 (SM-2, source không build lại được). **Đã gỡ** (2026-12-05) vì có Flashcards: xóa `/mnt/us/cards`, `/mnt/us/launcher/fonts`, launcher `system/apps/cards.sh` và task `kindle:cards-install`
- [x] **Flashcards** (`flashcards/`, 2026-12-05): app riêng trên titos-core, lịch ôn **FSRS** (fsrs-rs 7.0 vendor ở `flashcards/vendor/fsrs`, vá 2 chỗ `cfg_select!` để build bằng Rust 1.92). Bộ thẻ là file `.tsv`/`.txt` (mặt trước<TAB>mặt sau, đọc được bản xuất "Notes in Plain Text" của Anki) ở `/mnt/us/flashcards`; thẻ nhận diện bằng hash 2 mặt nên sửa file thoải mái. Lịch ôn ở `.schedule.json`, mọi lần trả lời ghi vào `review-log.tsv` (để sau này tối ưu tham số FSRS). Màn Review theo thiết kế: header Review/Decks/Stats, thẻ chữ serif tự co cỡ, sao, chế độ phóng to, Undo / Show answer / ⋯ (Star, Skip, Bury), 4 nút Again/Hard/Good/Easy kèm khoảng ôn kế tiếp, chân trang Today x/y + thanh tiến độ + Streak. Decks: danh sách bộ thẻ (new/due/total), Import from Documents. Stats: hôm nay, streak, tỉ lệ nhớ 30 ngày, New/Young/Mature, biểu đồ 7 ngày. 20 thẻ mới/ngày, ngày bắt đầu lúc 4 giờ sáng. Nút lật trang: tới = hiện đáp án rồi Good, lui = Again (hoặc Undo). Cài ở `/var/local/flashcards` (`mise run flashcards:deploy`), mở từ menu Applications của Titos (`system/apps/flashcards.sh`). Đã thử trên emulator (review, import, decks, stats, menu) và mở được trên máy
- [ ] Flashcards: thử bấm trên máy (bị Settings của phiên khác chồng lên), sleep/wake, USB drive mode; import `.apkg` và `vocab.db` của Kindle; tối ưu tham số FSRS từ `review-log.tsv`
- [x] **Settings** (`settings/`, 2026-12-05): chương trình riêng như Notes (dùng `titos_core::view::ui` và `titos_core::emulator`, bàn phím chép từ Notes), giao diện theo mẫu: trang chính 7 mục → Network, Display, Device Controls, Power & Sleep, Storage, Applications, System. Mở từ Titos: Tools → **Settings** (`system/apps/settings.sh`, Titos thoát rồi mở lại sau khi Settings thoát). Cài ở `/var/local/settings`, `mise run settings:deploy`, `settings:run` (qua SSH), `settings:emulator`.
  - Network: bật/tắt Wi‑Fi (`wifid enable`), mạng đang nối (bấm → thông tin kết nối từ thuộc tính `711`), quét (`scan` + `scanList`), nối mạng đã lưu (`cmConnect`), mạng mới/ẩn có mật khẩu (`createProfile`, như KOReader), quên mạng (`deleteProfile`). Mật khẩu không bao giờ đọc ra.
  - Display: độ sáng/ấm qua powerd (ghi cả `light.intensity`/`light.warmth` trong `titos.toml` của Titos), **Auto brightness** = `flAuto` của powerd (chạy được ở custom mode: thử 21 → 16 với 130 lux). Titos giờ để `flAuto` bật khi chạy, chỉnh độ sáng tay thì tắt nó (`frontlight/kindle.rs`). Dark mode (`inverted`), cỡ chữ sách mặc định, full refresh mỗi N trang + refresh ngay.
  - Device Controls: auto rotation / hướng màn hình (`rotation-lock`), đảo nút lật trang (`button-scheme`). Bỏ "Sleep cover": không thấy thuộc tính lipc nào cho nắp.
  - Power & Sleep: pin (sysfs: mức, trạng thái, sức khỏe, dung lượng, chu kỳ, nhiệt độ), auto sleep (`screenSaverTimeout`), màn hình ngủ (logo/bìa sách, `rest.sleep-screen` trong `titos.toml`), ngủ ngay (`powerd_test -p`; **lưu ý `powerd_test -h` = giữ nút nguồn**, không phải help).
  - Storage: /mnt/us theo loại + phân vùng /var/local, xóa cache (thumbnail sách/feed, archive.log). Applications: app đã cài và dung lượng. "File management", "Manage app visibility", "Launcher preferences" của mẫu chưa làm.
  - System: ngày giờ, 12/24 giờ (`time-format`), đồng bộ giờ (`ntpdate` + `hwclock -u -w`), múi giờ (ghi TZif v2 tự tạo vào `/var/local/system/tz` + `tzVar`, bản gốc ở `tz.orig`; máy không có zoneinfo), USB, SSH (chỉ xem: dropbear của Jobman, tắt từ đây dễ tự khóa mình), khởi động lại Titos/máy, thông tin máy.
  - Đã thử trên emulator mọi trang (kéo thanh trượt, nhập mạng ẩn, hộp xác nhận, phân trang). Trên máy: bản đầu segfault vì thiếu `.cargo/config.toml` (`-z lazy`), đã thêm; đã thử trên máy (2026-12-05): mọi trang hiện đúng số liệu thật (quét 16 mạng, thông tin kết nối, độ sáng, pin, bộ nhớ, About), màn hình đầu sau 0,7 s; `settings.sh` không chạy khi `titos.sh` đang chạy app khác. Đã deploy cả Titos: mở được từ Tools → Settings, thoát thì Titos mở lại; công tắc Auto brightness bật/tắt `flAuto` thật, kéo thanh độ sáng thì tắt đèn tự động và lưu vào `frontlight-levels` của Titos, Titos khởi động giữ đèn tự động. Chưa thử trên máy: kết nối mạng mới, quên mạng, đổi múi giờ, đồng bộ giờ, xóa cache
  - Máy hai lần "đứng" vài phút (04:15 và 04:23, log hệ thống im lặng, mạng USB/Wi‑Fi mất, bấm nút nguồn thì USB kết nối lại, uptime không reset, powerd không ghi suspend). Lần đầu Settings không chạy, nên chưa rõ nguyên nhân
- [x] **Yazi** (2026-12-05): từng chạy [Yazi](https://github.com/sxyazi/yazi) 26.9.1 trong một terminal e-ink trên titos-core (commit 4d81288). **Đã gỡ** (2026-12-05) vì có File Manager: xóa `/var/local/yazi`, `apps/yazi.sh`, thư mục `yazi/` và các task `yazi:*`
- [x] **File Manager** (`file-manager/`, 2026-12-05): app riêng trên titos-core, mục "Files" trong menu Applications của Titos, duyệt `/mnt/us`. Cài ở `/var/local/file-manager` (`mise run file-manager:deploy`), xem `file-manager/README.md`
- Chưa làm: Terminal, đồng hồ/lịch (đã có desk clock ở màn hình ngủ)…

