# Bước 0 – Jailbreak Kindle Oasis 3 (10th gen, FW 5.18.2)

Nguồn: KindleModding (Jailbreaking Wizard, các trang hướng dẫn từng phương pháp, What's Next, Prevent auto-update).
Tra cứu ngày 2026-12-03. Trước khi làm, xem lại trang gốc xem có gì thay đổi không.

## Chọn phương pháp

Kết quả theo dữ liệu của Jailbreaking Wizard (`jailbreaks.json`, `kindles.json`) cho máy **KOA3**
(Kindle Oasis 10th Generation), firmware **5.18.2**. Theo dữ liệu này, 5.18.2 cũng là firmware cuối cùng của dòng máy.

| Phương pháp | KOA3 + 5.18.2 | Cần quảng cáo | Cần đăng ký Amazon | Cần PC | Ghi chú |
|---|---|---|---|---|---|
| **SpiderCat** | ✅ **Wizard khuyên dùng** (5.16.3 – 5.19.5) | Không | Không | Không | Mở một cuốn sách là chạy, cần Wi‑Fi |
| Nosebleed | ✅ Thay thế (5.16.4 – 5.18.6) | Không | Không | Có | Copy 2 file + trình duyệt |
| Sanctuary | ✅ Thay thế (5.16.4 – 5.18.3) | Không | Không | Không | Qua trình duyệt, chờ tới 20 phút |
| AdBreak | ⚠️ Chỉ khi máy có quảng cáo | **Có** | Có | Có | Phải bật Special Offers tạm thời |
| WinterBreak | ❌ Chỉ tới 5.18.0.2 | | | | |
| WinterBreak2 | ❌ Chỉ tới 5.16.3 | | | | |
| Véra, Shadow, SpringBreak | ❌ Không hỗ trợ KOA3 | | | | |

→ **Dùng SpiderCat.** Nếu không được thì thử Nosebleed. AdBreak là lựa chọn cuối cùng.

> Lưu ý: kết quả trên lấy từ bảng dữ liệu của Wizard. Bản thân các trang hướng dẫn không nhắc tên Oasis.
> Chạy lại Wizard tại https://kindlemodding.org (Jailbreaking Wizard) để xác nhận lần cuối.

Trong hướng dẫn này, `$KINDLE` là thư mục Kindle được mount trên PC (kiểm tra bằng `lsblk -f` hoặc Dolphin):
```bash
KINDLE=/run/media/cole/Kindle   # sửa lại cho đúng
```

---

## 0.1 Kiểm tra firmware
- [ ] Bật **Airplane mode** ngay.
- [ ] Vào ⋮ → Settings → Device Options → Device Info và ghi lại chuỗi firmware đầy đủ.

## 0.2 Chặn auto-update bằng cách làm đầy bộ nhớ
SpiderCat cần **Wi‑Fi bật suốt quá trình**, và Kindle có thể tự tải firmware mới trong lúc đó.
Nếu bộ nhớ chỉ còn khoảng 50–90 MB trống, bản update không cài được.

- [ ] Cắm USB và xóa mọi file `update*.bin` hoặc `update.bin.tmp.partial` ở thư mục gốc (nếu có).
- [ ] Nếu định nạp sách SpiderCat qua USB (cách B ở 0.3): **copy sách vào trước khi chạy filler**.
- [ ] Tải `Filler.sh` từ https://github.com/bastianmarin/Kindle-Filler-Disk, **đọc qua nội dung** rồi copy vào `$KINDLE` và chạy:
  ```bash
  cd "$KINDLE" && chmod +x Filler.sh && ./Filler.sh
  ```
- [ ] Eject máy, kiểm tra Device Info: còn khoảng **50–90 MB trống** là đạt.

## 0.3 Chạy SpiderCat
Lấy cuốn sách SpiderCat bằng **một trong hai cách**:
- **A. Bằng trình duyệt trên Kindle:** tắt Airplane mode, kết nối Wi‑Fi, vào ⋮ → Web Browser, mở `https://kindlemodding.org/spidercat` và tải sách.
- **B. Bằng PC:** tải `https://kindlemodding.org/spidercat/spidercat.azw3` rồi copy vào thư mục `documents`:
  ```bash
  cp ~/Downloads/spidercat.azw3 "$KINDLE/documents/" && sync
  ```

Sau đó:
- [ ] Đảm bảo **Wi‑Fi đang bật**. Không tắt Wi‑Fi cho đến khi máy khởi động lại.
- [ ] Mở sách SpiderCat trong thư viện. Sau vài giây sẽ thấy một trang trắng, rồi chữ bắt đầu chạy xuống.
- [ ] Chờ dòng **"Restarting Kindle"**, máy sẽ tự khởi động lại.

**Lỗi thường gặp:**
- Popup "Application error": bỏ qua.
- Dòng cuối là `abort:no-firm` thay vì `executing`: model hoặc firmware không khớp. Kiểm tra lại bước 0.1.
- Nếu SpiderCat không chạy được, thử **Nosebleed** (xem trang hướng dẫn gốc trên kindlemodding.org).

## 0.4 Sau khi jailbreak
Hệ jailbreak mới tự chặn update. Nó không dùng KUAL hay MRPI nữa mà dùng **KPM** (trình quản lý package)
và **Jobman** (công cụ quản lý jailbreak).

- [ ] Cắm USB, xóa file `update*.bin` / `update.bin.tmp.partial` ở thư mục gốc nếu có.
- [ ] Reboot với Wi‑Fi bật.
- [ ] Gõ vào **ô tìm kiếm** trên màn hình chính:
  ```
  ;kpm update
  ;kpm install jobman
  ```
  Bấm vào scriptlet Jobman mới xuất hiện (hoặc gõ `;kpm launch jobman`).
  (Từ 2026-12-05 launcher Jobman nằm ở `/mnt/us/Applications/Jobman/jobman.sh`, chỉ mở bằng `;kpm launch jobman`.)
- [ ] Trong Jobman: **kiểm tra update đang bị chặn** và bật **SSH** (qua USB hoặc Wi‑Fi).
- [ ] Đã xác nhận update bị chặn thì mới xóa filler và sách SpiderCat:
  ```bash
  rm -rf "$KINDLE/fill_disk" "$KINDLE/documents/spidercat"*
  ```
- [ ] Backup toàn bộ bộ nhớ ra PC:
  ```bash
  B=backup/mnt-us-$(date +%F) && mkdir -p "$B" && rsync -rt --modify-window=2 "$KINDLE/" "$B/"
  ```
  Backup nằm trong `backup/` của dự án (đã `.gitignore`).
- (Đã bỏ, 2026-12-04) Script reset `/mnt/us` `restore-backup.sh` và ảnh gốc của nó: script xóa luôn cả jailbreak (`jobman/`, `kmc/`, `libkh/`).

## 0.5 Jobman: chặn update và SSH qua USB
Thông tin lấy từ mã nguồn Jobman (https://github.com/KindleTweaks/jobman), chưa kiểm chứng trên máy.

**Màn hình chính** có 5 thẻ: *Update Blocking*, *SSH & USB Networking*, *Environment Update*,
*Battery Health*, *Recovery Management*. Nút ← ở góc trên bên phải để quay lại, nút × để thoát.

**Chặn update:**
- [ ] Bấm **Update Blocking**.
- [ ] Nếu thấy *"OTA updates are currently **disabled**."* → đã chặn, xong.
- [ ] Nếu thấy *"... **enabled**."* → bấm **Disable OTA Updates**. Máy sẽ khởi động lại;
      mở lại Jobman để kiểm tra đã hiện *disabled*.
- Không bấm *Enable OTA Updates* (nút này bật update lại).
- Jobman chặn bằng cách đổi tên `/usr/bin/otaupd` và `/usr/bin/otav3` thành `.bck`.

**Xóa filler (làm trước khi bật SSH qua USB)**, vì khi bật USB networking, Kindle không còn hiện ra như ổ USB nữa.

**SSH qua USB:**
- [ ] Cắm cáp vào PC. Trong Jobman bấm **SSH & USB Networking** → **Enable USB SSH**.
- [ ] Trang này hiện IP `192.168.15.244`, port 22, mật khẩu mặc định `kindle`
      (cấu hình ở `/mnt/us/jobman/ssh/etc/config.toml`).
- [ ] Trên PC, đặt IP cho card mạng USB mới xuất hiện:
  ```bash
  ip -br link                                   # tìm interface mới (usb0, enp...u1...)
  IF=usb0                                       # sửa lại cho đúng
  sudo ip addr add 192.168.15.201/24 dev "$IF"
  sudo ip link set "$IF" up
  ssh root@192.168.15.244                       # mật khẩu: kindle
  ```
- **Đã kiểm chứng (2026-12-03):** PC có card mạng `enp10s0u2i1`, kết nối NetworkManager `kindle-usb` (192.168.15.201),
  user `root`, mật khẩu `kindle`.
- **Đăng nhập bằng key KHÔNG chạy** với dropbear của Jobman. Bản vá của Jobman ghi cứng đường dẫn
  `/mnt/us/jobman/ssh/etc/dropbear/authorized_keys` và tắt kiểm tra quyền file, nhưng key đặt ở đó vẫn bị từ chối;
  chưa rõ vì sao. **Quyết định: chỉ dùng mật khẩu**; các file key đã tạo trên Kindle đã được xóa (2026-12-03).
  Để không phải gõ mật khẩu nhiều lần trong một phiên làm việc, có thể mở kết nối chủ:
  ```bash
  ssh -fN -o ControlMaster=yes -o ControlPath=~/.ssh/kindle-ctl -o ControlPersist=4h kindle
  ssh -o ControlPath=~/.ssh/kindle-ctl kindle '<lệnh>'
  ```
- **Lỗi đã biết trên Oasis 3 (jobman issue #10):** nút **Disable USB SSH** báo "Path is nonexistent!",
  vì UDC của máy tên là `ci_hdrc.0`, không khớp mẫu `*.usb` mà Jobman tìm. **Đừng bấm nút đó.** Muốn lấy lại chế độ ổ USB thì:
  - reboot Kindle, hoặc
  - qua SSH: `lipc-set-prop com.lab126.volumd useUsbForNetwork 0` (chưa thử)
- **Đổi mật khẩu mặc định** trước khi bật SSH qua Wi‑Fi.
- Chưa bật **Recovery Management** (thử nghiệm), và không cần **Environment Update**.

## Xong bước 0 khi
- Gõ được lệnh `;kpm` và Jobman chạy được
- Jobman báo update đang bị chặn
- SSH vào được máy từ PC
- Reboot vẫn còn jailbreak

Xong thì gửi lại kết quả của các lệnh sau (chạy qua SSH) để làm bước 1:
```sh
cat /etc/prettyversion.txt
initctl list
free
df -h
```

## Chưa rõ hoặc cần kiểm tra lại
- Vì sao dropbear của Jobman từ chối key (xem 0.5).
- Tính năng Recovery của Jobman được ghi là thử nghiệm. **Chưa bật** cho đến khi đọc kỹ trang Kindle Recovery.
- Tên file filler sau khi chạy có thể khác `fill_disk`. Kiểm tra trước khi xóa.

## Nguồn
- Dữ liệu Wizard: https://raw.githubusercontent.com/KindleModding/kindlemodding.github.io/main/static/jailbreaks.json
- SpiderCat: https://raw.githubusercontent.com/KindleModding/kindlemodding.github.io/main/content/jailbreaking/SpiderCat/__index.md
- Nosebleed: https://raw.githubusercontent.com/KindleModding/kindlemodding.github.io/main/content/jailbreaking/Nosebleed/__index.md
- What's Next: https://raw.githubusercontent.com/KindleModding/kindlemodding.github.io/main/content/jailbreaking/whats-next/_index.md
- Prevent auto-update: https://raw.githubusercontent.com/KindleModding/kindlemodding.github.io/main/content/jailbreaking/prevent-auto-update/__index.md
