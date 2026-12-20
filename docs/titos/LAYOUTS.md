# Layout của Home: mô tả bằng file, xem trước, tải về

Làm 2026-12-15. Phần chung nằm ở `crates/ui/src/home_layout.rs`. Gói layout tải từ catalog
titos-extras, giống theme và icon pack (xem [EXTRAS.md](EXTRAS.md)).

## Layout, theme, hình nền: cái nào là cái nào

| | Là gì | Ở đâu |
|---|---|---|
| **Layout** | Các thẻ của Home nằm ở đâu: lời chào, sách đang đọc, phím tắt, thư viện… | `home.layout` |
| **Home picture** | Tranh nằm sau các thẻ, layout nào cũng vậy | `home.picture` |
| **Theme** | Một bộ chọn sẵn: layout, icon, font, tranh Home, màn hình ngủ, dark mode | `appearance.theme` |

Layout **không mang tranh**. Hình nền là việc của Home picture (người dùng tự đặt, hoặc theme đặt).
Tranh vẽ trong các thẻ (kiểu Wibu) lấy từ icon pack (`art-*.png`). Vì vậy một layout dùng được với
mọi tranh và mọi icon pack. Muốn layout đi kèm tranh thì làm một theme gồm cả hai.

## Settings

**Settings → Appearance → Home layout**:

- Mỗi layout có một **bản phác** màn hình (thanh trạng thái, các thẻ có ghi tên, thanh dưới).
  Bản phác vẽ từ đúng hàm `home_layout::place` mà Titos dùng, nên các thẻ nằm đúng chỗ như trên máy.
- Các nhóm: **Titos' layouts** (Classic, Dashboard, Wibu), **Downloaded** (bản mới cập nhật ở
  Appearance → Extras), **More layouts** (của catalog, có **Download**). Layout chưa tải vẫn có bản phác,
  vì catalog chứa luôn `layout.toml` của nó (`sketch` trong `index.json`).
- Chạm vào một layout để mở **Layout preview**: bản phác lớn, kèm nút **Use …** hoặc
  **Download and use** (tải xong thì dùng luôn).
- Gỡ layout đang dùng thì Home quay về Classic.

## File `layout.toml`

Classic là code của Titos (thanh bên trái, các kệ sách). Dashboard và Wibu
(`crates/ui/src/layouts/*.toml`) cùng các layout tải về đều là file:

```toml
name = "Bookworm"
description = "A large current book, the library beside the week's reading"
style = "plain"        # plain | wibu (thẻ bo tròn hơn, tab dạng viên thuốc, huy hiệu trên bìa)
margin = 40            # trái, phải (pixel của Oasis, 300 dpi)
gap = 24               # giữa các thẻ
top = 24               # trên hàng đầu, dưới hàng cuối
bottom = 24
corner-art = false     # tranh `corner` của icon pack ở góc trái dưới (Wibu)

[[row]]                # các hàng, từ trên xuống
height = 520           # pixel, hoặc "rest": phần còn lại, chia đều cho các hàng "rest"
min-height = 0         # thiếu chỗ thì bỏ cả hàng
gap = 24               # khoảng dưới hàng này (mặc định: gap ở trên)
blocks = [{ kind = "reading" }]

[[row]]
blocks = [
  { kind = "library", width = 58 },          # width: % bề ngang; khối không ghi chia phần còn lại
  { kind = "column", blocks = [              # column: các khối xếp dọc
    { kind = "activity", height = 360 },
    { kind = "recent", min-height = 220 },   # không đủ chỗ thì bỏ, phần của nó cho khối khác
  ] },
]
```

Các khối (`kind`):

| kind | Là | Tùy chọn |
|---|---|---|
| `greeting` | “Good afternoon”, ngày, một câu; tranh của Titos khi Home picture là Titos | |
| `banner` | Logo, tên Kindle (`home.name`), tranh `banner` của icon pack | |
| `reading` | Sách đang đọc | `heading = "Reading"`, `art = "reading"` |
| `shortcuts` | Hàng phím tắt: ba ô của Dashboard, hoặc `apps` | `apps = [...]`, `icons-only = true` |
| `library` | Thư viện, có bộ lọc | `filters = false` |
| `activity` | Đọc trong tuần | `art = "insights"` |
| `recent` | Sách mới thêm | |
| `suggestions` | Vài sách chưa mở | |
| `art` | Một tranh của icon pack; icon pack không có thì bỏ, chỗ cho khối khác | `art = "suggestions"` |
| `space` | Chỗ trống | |
| `column` | Các khối xếp dọc | `blocks` |
| `card` | Các khối xếp dọc trong một thẻ, có đường kẻ giữa (khối bên trong vẽ không viền) | `blocks` |

`apps`: `calendar`, `notes`, `sudoku`, `flashcards`, `files`, `transfer` (ứng dụng), `folders`,
`highlights`, `annotations`, `history`, `collections`, `insights` (danh sách của Home).
Tranh (`art`): `banner`, `reading`, `insights`, `suggestions`, `corner`.

Trong column và card, khối dùng `height` (pixel hoặc `"rest"`) và `min-height`. Khối không đủ
`min-height` bị bỏ (bỏ khối sau cùng trước), phần của nó chia cho các khối còn lại. Thẻ Library +
Suggestions của Wibu chia đôi như vậy: thấp quá thì chỉ còn Library.

File sai (khóa lạ, khối lạ, tranh lạ, rộng quá 100%…) thì không cài được (`home_layout::parse`,
kiểm tra cả lúc build ở titos-extras). Nếu file trên máy hỏng, Home dùng Classic và ghi lỗi ra
stderr.

## Code

- `crates/ui/src/home_layout.rs`: `Layout`, `parse`, `load` (Titos' + `/mnt/us/.titos-extras/layouts`,
  `$TITOS_LAYOUTS` cho giả lập), `place` (khối nào, ở đâu), `sketch` (thêm bản phác của Classic).
- `apps/home/src/view/home/mod.rs`: `Home::place_cards` tạo thẻ cho từng khối `place` trả về.
  Classic vẫn là `place_classic`. Dashboard và Wibu chuyển sang file, kiểm tra bằng ảnh chụp giả
  lập: giống từng pixel với code cũ (Wibu: `width = 59.2` để khe giữa hai cột đúng chỗ cũ).
- `crates/ui/src/extras.rs`: loại gói `layouts` (chỉ `layout.toml` và giấy phép; cài thì kiểm tra
  file, không cho trùng tên với layout của Titos).
- `apps/settings`: `Page::Appearance`, `Page::Layouts`, `Page::LayoutPreview`, `Kind::Layout`
  (dòng có bản phác), `Kind::Sketch` (bản phác lớn), `draw::draw_sketch`, `Action::UseLayout`.

## Chưa làm

- Chưa thử trên Kindle thật. Trên giả lập: tải Bookworm từ catalog cục bộ có ký, dùng luôn; Titos
  vẽ Bookworm, Calm, Picnic.
- Bản phác chưa vẽ nội dung thật (bìa sách, icon), chỉ khung và tên thẻ.
- Layout chưa đổi được Library screen và Feed (chỉ màn Home).
