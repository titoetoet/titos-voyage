# Extras: tải theme, layout, icon pack, font, tranh từ Settings

Thiết kế và làm 2026-12-15. Nội dung gói nằm ở repo riêng
[titoetoet/titos-extras](https://github.com/titoetoet/titos-extras) (README ở đó: định dạng gói,
cách phát hành). Tài liệu này là phía Titos.

## Người dùng thấy gì

Mọi thứ về giao diện nằm ở **Settings → Appearance**, một nhóm của trang chính (từ 2026-12-15;
trước đó là Settings → Home → Appearance, còn việc tải nằm riêng ở Home → Downloads). Theme ở
trên cùng (đặt mọi thứ bên dưới cùng lúc), rồi **Each on its own**: Home layout, Icons, System
font, Home picture, Sleep screen, Name on Home; cuối cùng **Extras**. Đổi một mục sau khi chọn
theme thì theme vẫn giữ, tên ghi thêm “(changed)”. Layout: xem [LAYOUTS.md](LAYOUTS.md).

Nguyên tắc: **tải ngay ở chỗ chọn, mỗi thứ một chỗ**.

- **Themes, Home layout, Icons, Home picture → Pictures, Sleep screen**: các thứ đã có trên máy ở
  trên (chọn bằng vòng tròn), rồi **More themes / More layouts / More icon packs / More
  pictures**: gói của catalog chưa có trên máy, mỗi gói một nút **Download**.
- **Font sách**: trong reader, **Aa → Typeface**. Font của catalog chưa tải hiện màu xám cuối lưới,
  ghi “Download · cỡ”; chạm vào là tải (bật Wi-Fi nếu cần) rồi dùng luôn
  (`view/reader/font_extras.rs`). Settings không còn lối vào font sách.
- **Appearance → Extras**: chỉ để quản lý gói đã tải, theo loại: **Update** (có bản mới) hoặc
  **Remove** (hỏi lại trước khi xóa); **Update all** ở trên cùng khi có bản mới. Dòng phụ của
  mục Extras ghi số bản cập nhật đang chờ.
- Catalog tự đọc lại khi mở các trang trên nếu đã cũ hơn 6 giờ và Wi-Fi đang nối; không thì dùng
  catalog lưu lần trước (đọc được khi không có mạng; reader cũng đọc bản này). Không có nút “Look
  for new packs”: chỉ khi chưa từng đọc được (**See what's available**) hoặc lỗi (**Try again**)
  mới có một dòng để hỏi lại.

Gỡ icon pack đang dùng thì Titos quay về icon mặc định.

### Themes

**Settings → Appearance → Theme**. Một theme đặt cùng lúc nhiều cài đặt:
layout Home, icon pack, font hệ thống, tranh Home, màn hình ngủ (mục nào theme không ghi thì giữ
nguyên). `reading-font` và `dark-mode` trong `theme.toml` được đọc nhưng bỏ qua: font sách và
trang tối là của reader. Trang Themes:

- **Titos' own look**: không dùng theme; chọn nó là trả lại các cài đặt từ trước khi dùng theme.
- Các theme đã tải, chọn bằng vòng tròn (hỏi lại, nói rõ theme đặt những gì). Bản mới cập nhật
  ở Extras; cập nhật theme đang dùng thì áp dụng lại luôn.
- **More themes**: theme của catalog. Tải theme là tải luôn các gói nó cần (`requires`);
  chọn một theme thiếu gói (bị xóa) thì các gói đó được tải lại trước.

Lần đầu chọn một theme, Settings lưu các cài đặt nó sẽ đổi vào
`/mnt/us/.titos-extras/before-theme.toml`; đổi qua lại giữa các theme không ghi đè file đó.
Titos' own look (hoặc gỡ theme đang dùng) đặt lại đúng các giá trị đó (xóa những khóa trước đó
chưa có) và xóa file. Theme đang dùng ghi ở `appearance.theme` trong titos.toml.

`theme.toml` của một theme (đọc bằng `ui::extras::theme`, kiểm tra cả lúc build ở titos-extras):

```toml
requires = ["wibu", "literata"]   # gói của catalog mà theme dùng
[settings]
layout = "wibu"                   # classic | dashboard | wibu | id một gói layout (ghi cả vào requires)
icons = "wibu"                    # id icon pack, hoặc "default"
system-font = "noto-sans"         # khóa của UiFont
reading-font = "Literata"         # tên họ font
home-picture = "titos:"           # "titos:", "none:" hoặc home/<tranh của theme>
sleep-screen = "sleep/moon.png"   # "logo:", "cover:" hoặc sleep/<tranh của theme>
dark-mode = false
```

Tranh của theme nằm trong thư mục của theme (`/mnt/us/.titos-extras/themes/<id>/home|sleep/`),
không lẫn vào thư mục tranh của người dùng; titos.toml ghi đường dẫn đầy đủ.

## Code

- `crates/ui/src/extras.rs`: catalog (tải, kiểm tra chữ ký, lưu), cài (tải bằng curl, kiểm tra
  kích thước và sha256 trong index, giải nén `.tar.gz`, chỉ lấy file thường dưới `files/`, đường
  dẫn không ra khỏi thư mục, chỉ những loại file loại gói đó được mang), cập nhật (xóa đúng các file
  của phiên bản cũ), gỡ. `installed.json` ghi gói nào, phiên bản nào, file nào.
- `apps/settings`: `Page::Extras(Option<ExtraKind>)`, `Kind::Pack` (dòng có vòng chọn và một nút
  riêng: Download / Update / Remove), `Action::ExtraInstall`, `ExtraRemove`, `ExtrasRefresh`;
  việc tải chạy trên thread (`Done::Catalog`, `Done::ExtraInstalled`).

## Nơi để

| | Kindle | Giả lập Settings |
|---|---|---|
| Icon pack | `/mnt/us/icons/<id>/` | `settings-data/icons/` |
| Font | `/mnt/us/fonts/<id>/` (hoặc `reading.font-folder`) | `settings-data/fonts/` |
| Tranh | `/mnt/us/wallpapers/home/`, `…/sleep/` | `settings-data/wallpapers/` |
| Theme (`theme.toml`, tranh của nó) | `/mnt/us/.titos-extras/themes/<id>/` | `settings-data/extras/themes/` |
| Layout (`layout.toml`) | `/mnt/us/.titos-extras/layouts/<id>/` | `settings-data/extras/layouts/` (Titos giả lập: `TITOS_LAYOUTS`) |
| Catalog đã lưu, `installed.json`, file tải tạm | `/mnt/us/.titos-extras/` | `settings-data/extras/` |

**Chép tay** cũng được: một thư mục `<id>` đặt đúng chỗ ở bảng trên (icon pack, font: có file; layout:
có `layout.toml`; theme: có `theme.toml`) được tính là đã có trên máy (`extras::present`, câu trả lời
duy nhất mọi trang dùng). Settings hiện gói đó là "On this Kindle" thay cho nút Download, theme và layout
chép tay có trong danh sách để chọn, và theme cần gói đó thì dùng luôn bản chép tay.

Cài vào chỗ đã có gì đó thì không bao giờ báo lỗi. Thư mục của gói (chép tay, hay một lần cài dở): file
trùng tên được thay bằng file của gói, file khác để nguyên. Tranh nằm chung thư mục với ảnh của người
dùng: ảnh trùng tên được giữ, gói bỏ file đó. Remove chỉ xoá file của gói.

**Áp dụng theme**: chạm vào theme thì những gói nó cần mà chưa có được tải về một lần ("Downloading … for
…"), xong thì áp dụng với những gì đang có ("… is on", hoặc "… is on, without …"). Không bao giờ tải lại
sau đó, dù thiếu gì: mỗi lần chạm nhiều nhất hai thông báo. Chạm lại trong lúc đang tải thì không có gì
thêm. Tải không được thì "… isn't on: …".

## Cấu hình (`titos.toml`)

```toml
[extras]
catalog = "https://github.com/titoetoet/titos-extras/releases/download/catalog/"  # mặc định
# catalog = ""   # tắt
```

Một thư mục (đọc `index.json` trong đó) hoặc URL của chính file index. Đổi sang server khác
(R2, server riêng) chỉ cần chép các file của release `catalog` sang đó và đổi URL này.

## Chữ ký

`deploy/titos-extras.pub` (định dạng của minisign: dòng chú thích rồi dòng khóa) được nhúng vào
Settings lúc build. Catalog phải có `index.json.minisig` hợp lệ với trusted comment bắt đầu bằng
`titos-extras catalog`, không thì bị từ chối. Action của titos-extras ký bằng secret
`MINISIGN_SECRET_KEY` (đặt từ 2026-12-15). Nếu file `.pub` để trống khóa, catalog được nhận như
tải qua HTTPS, sha256 từng gói vẫn được kiểm tra. Khóa này khác khóa
cập nhật hệ thống (`titos-update.pub`): lộ khóa extras cũng không cài được code lên máy.

## Chưa làm

- Ảnh xem trước cho theme (layout thì đã có bản phác, xem LAYOUTS.md).
- Thanh tiến độ khi tải (gói hiện chỉ vài MB).
- Chưa thử trên Kindle thật. Trên giả lập: catalog phục vụ từ máy (tải, cập nhật 1.0.0 → 1.1.0, trang Downloads) và catalog thật trên GitHub, có ký (tải Wibu); themes với catalog cục bộ có ký (tải Cozy Wibu kéo theo Wibu và Literata, áp dụng, đổi sang Quiet, Titos' own look trả lại cài đặt cũ).
