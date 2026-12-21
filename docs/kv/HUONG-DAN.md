# Jailbreak Kindle Voyage + cài Titos

Tra cứu 2026-12-20 (KindleModding `jailbreaks.json`, repo `titoetoet/titos` bản v0.1.0-b1660).

> ⚠️ Titos **chưa từng chạy trên một Voyage thật** (tác giả ghi "not yet tried",
> `docs/kv/PORT.md`). Jailbreak thì an toàn và phổ biến; còn Titos trên Voyage là thử nghiệm.
> Lối thoát: tạo file `DISABLE_LAUNCHER` ở gốc ổ Kindle thì Titos không tự mở khi khởi động.

**Máy này (2026-12-20):** Voyage Wi‑Fi (mã 13), firmware **5.6.5**, còn trống 2,3 GB, chưa có
file `update*.bin`. `winterbreak2/` đã chép vào gốc. Cáp/cổng USB lúc được lúc không (lỗi -71).
WinterBreak2 trên 5.6.5 chỉ hiện "tải .mobi" rồi thôi (như issue #11 của Winterbreak2) → chép
`update_kindle_voyage_5.13.6.bin` (MD5 f588ea0c…, của Amazon) vào gốc để nâng lên 5.13.6, rồi chạy lại.
2026-12-21: đã lên 5.13.6, jailbreak có `libkh/bin/fbink`, `kmc/kpm`. **Jobman không có cho Voyage**
(repo KPM chính thức chỉ có jobman `kindlehf`; Voyage là `kindlepw2`). Đã chép `Titos.sh` vào
`documents/` qua USB, xoá `winterbreak2/`.

## 0. Kiểm tra firmware
- Bật **Airplane mode**.
- Menu → Settings → Device Options → Device Info: ghi lại firmware.
- Voyage nằm trong 5.6.1.1 → 5.13.6 (5.13.6 là bản cuối) → dùng **WinterBreak2**
  (không cần đăng ký Amazon). Không được thì dùng WinterBreak (cần đăng ký).

## 1. Chặn tự cập nhật (nếu firmware < 5.13.6)
Đã ở 5.13.6 thì Amazon không còn bản mới để đẩy, có thể bỏ qua.
Nếu thấp hơn: cắm USB, xoá `update*.bin` / `update.bin.tmp.partial` ở gốc, chạy
`Filler.sh` (https://github.com/bastianmarin/Kindle-Filler-Disk) để còn 50–90 MB trống.

## 2. WinterBreak2
1. Cắm Kindle vào PC, giải nén `wb2.zip` vào **gốc** ổ Kindle → có thư mục `winterbreak2/`.
   (Zip chỉ có một file `dialoger.html`; nó chạy `curl https://kindlemodding.org/jb.sh | sh`
   bằng quyền root — script jailbreak chính thức của KindleModding.)
2. Eject, tắt Airplane mode, kết nối Wi‑Fi.
3. Menu → **Experimental Browser** → mở `https://penguins184.xyz/wb2` → bấm **Jailbreak**.
4. Chờ xong, máy khởi động lại. Update được chặn tự động.
5. Cắm USB: xoá `update*.bin`, thư mục filler (nếu có) và `winterbreak2/`.

Kiểm tra: gõ `;kpm update` vào ô tìm kiếm trên màn hình chính phải chạy được.

## 3. (Khuyên làm) Jobman, SSH, sao lưu
```
;kpm install jobman
;kpm launch jobman
```
Trong Jobman: **Update Blocking** phải báo *disabled*. Bật **USB SSH** nếu muốn sao lưu/probe
(`root@192.168.15.244`, mật khẩu `kindle`). Tác giả Titos khuyên chạy
`tools/probe-kindle.sh` và `tools/backup-emmc.sh` trước khi cài lên Voyage.

## 4. Cài Titos
Wi‑Fi bật, gõ vào ô tìm kiếm, từng dòng:
```
;kpm add-repo titoetoet.github.io/titos/kpm.json
;kpm update
;kpm install titos
```
Installer tự chọn gói `oasis2` (soft-float, Cortex-A9) cho Voyage, tải qua HTTPS, kiểm sha256,
rồi mở Titos. Sau đó **Titos** có trong Library.

Nếu `add-repo` không nhận: tải `Titos.sh` từ https://titoetoet.github.io/titos/ và chép vào
`documents/` qua USB.

## 5. Kiểm tra trên máy (các điểm chưa ai thử trên Voyage)
Chạm 4 góc đúng chỗ · PagePress hai bên (vạch = tới, chấm = lùi) · lật trang không bóng mờ ·
đèn về 0 tắt hẳn · ngủ/thức · pin. Titos chết ngay khi mở → xem `info.log`.

## Gỡ / thoát
- Không tự mở: Settings → This Kindle → Open at startup, hoặc tạo file `DISABLE_LAUNCHER` ở gốc.
- `;kpm uninstall titos` bỏ mục Library. Từ Titos luôn quay về UI Amazon được qua Applications.
