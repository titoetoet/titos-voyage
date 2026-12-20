# Bluetooth trên Kindle Oasis 3 (đã jailbreak)

Nghiên cứu 2026-12-05. Máy: Kindle Oasis 3, FW 5.18.2, kernel `4.1.15-lab126`, armv7l.
Phần "Trên máy" là đo trực tiếp (chỉ đọc, ở custom mode). Phần "Cộng đồng" lấy từ các dự án công khai, **chưa kiểm chứng trên máy này**.

## 0. Kết quả thử trên máy (2026-12-05) — ĐÃ CHẠY

Ở custom mode (framework/UI Amazon tắt), tai nghe OpenFit 2 by Shokz, **nghe rõ tiếng**. Chỉ dùng lệnh có sẵn:

```sh
start btfd                                            # kéo theo btd, audiomgrd, bsa_server khi bật radio
lipc-set-prop -s com.lab126.btfd BTenable 1:1         # chờ BTstate=1 (~4 s)
lipc-set-prop -i com.lab126.btfd DiscoverA2DP 1       # quét ~2 s
lipc-hash-prop com.lab126.btfd ListDiscovered         # khoá: bd_name, bd_address, is_paired, is_connected, is_confirmed_a2dp_sink, rssi…
lipc-set-prop -s com.lab126.btfd Bond <MAC>           # ~3 s, KHÔNG có hộp thoại xác nhận
lipc-set-prop -s com.lab126.btfd Connect <MAC>        # chờ audiomgrd audioOutputConnected=1 (~2 s)
lipc-set-prop -s com.lab126.audiomgrd setFocus Music
… | gst-launch-0.10 fdsrc ! "audio/x-raw-int,rate=48000,channels=2,width=16,depth=16,signed=true,endianness=1234" ! mixersink stream-type=Music sync=true
stop btfd                                             # về lại custom mode; dừng luôn btd/audiomgrd/bsa_server
```

- Cả hai biến thể đều ra tiếng: `mixersink stream-type=Music sync=true` + `setFocus` (kiểu audiobook.koplugin) **và** `queue ! mixersink` không `setFocus` (kiểu KinAMP). Pipeline chạy đúng thời gian thực (`MixerSinkClock`).
- Ghép đôi lưu ở `/var/local/zbluetooth/` (`bt_devices.xml`, `reconnect_devices.xml`), còn nguyên sau `stop btfd`.
- **Tự nối lại**: `stop btfd` → `start btfd` → `BTenable 1:1` ⇒ tai nghe tự kết nối và `audioOutputConnected=1` sau ~3 s, không cần `Connect`. Lúc đó `BTstate=2` (có vẻ = đã kết nối thiết bị; 1 = radio bật).
- `BTconnectedDevName` chỉ đọc được khi có thiết bị kết nối (nếu không: `lipcErrOperationNotAllowed`).
- `ensureBTconnection` là **Str** trên 5.18.2; giá trị `1` bị từ chối (`lipcErrInvalidArg`) — chưa biết định dạng (có thể là MAC). Chưa giải được việc tự ngắt sau 20 phút.
- Ngay sau khi bật radio, SSH qua Wi-Fi rớt ~30 s rồi tự hồi (chip combo BCM4343W, có thể do coexistence) — chưa rõ nguyên nhân.
- Giết `gst-launch` bằng SIGKILL rồi mở lại: vẫn có tiếng. Rảnh 90 s rồi phát: vẫn có tiếng, `audioOutputConnected` vẫn 1 (khác báo cáo PW11 của audiobook.koplugin) → **không cần keepalive im lặng** khi tạm dừng.
- **Quick settings của Titos** (2026-12-05, đã thử trên máy): ô Bluetooth bật = `start btfd` + `BTenable 1:1` rồi chờ tai nghe tự nối lại (báo tên), tắt = `BTenable 0:1` + `stop btfd`; Airplane tắt cả Wi-Fi lẫn Bluetooth. Code: `crates/core/src/kindle.rs` (`mod bluetooth`), `view/home/widgets.rs`.
- **App Audiobooks đã dùng đường này** (2026-12-05, nghe thử sách Headspace lồng tiếng Việt qua tai nghe): chỉ phát qua `mixersink` khi `audioOutputConnected`=1, **không tự bật/tắt Bluetooth** — việc đó ở quick settings của Titos. Xem `audiobooks/README.md`.
- **Đuôi âm thanh khi EOS** (2026-12-06, đo trên máy): `gst-launch … mixersink stream-type=Music sync=true` nhận EOS và tự thoát (exit 0) khoảng 0,8 s **trước** khi tiếng cuối được nghe (2,5 s âm thanh → chạy 1,70 s); audiomgrd xả phần còn trong ring (`MixerSink:Stop:Music … Flushed`) → mất đuôi. Thêm 1 s im lặng vào cuối thì nghe đủ. Audiobooks làm vậy trong `Sink::drain` (`MIXER_TAIL_FRAMES`).
- **App Cài đặt có trang Bluetooth** (2026-12-05): bật/tắt radio (giống ô quick settings của Titos), danh sách thiết bị đã ghép đôi (radio tắt thì đọc `/var/local/zbluetooth/bt_devices.xml`, bật thì `ListPaired`), tìm thiết bị (`DiscoverA2DP` → `ListDiscovered`), ghép đôi (`Bond` rồi `Connect`), kết nối/ngắt (`Connect`/`Disconnect`), quên (`Unbond`). Khoá hash đo trên máy: `bd_name`, `bd_address`, `class_of_device`, `is_paired`, `is_connected` (int). Code: `settings/src/sys.rs` (phần Bluetooth).
- Chưa thử: tạm dừng rất lâu (nhiều phút / sau khi máy ngủ), nút tai nghe (`BTavrcpCommand`), mức pin.

## 1. Phần cứng và kernel (trên máy)

- Chip combo Broadcom **BCM4343W**: Wi-Fi qua SDIO (module `bcmdhd`), Bluetooth qua UART **`/dev/ttymxc2`**.
- GPIO: `bt_reset`=74, `bt_dev_wake`=72, `bt_host_wake`=73 (IRQ 102); tiến trình kernel `btpowercontrol`.
- Firmware chip: `/opt/brcm_4343w/bluetooth/firmware/BCM4343A1_001.002.009.0152.0517.hcd` (cùng thư mục có các bản cũ và một `sample.wav` để thử âm thanh).
- Kernel có BlueZ core built-in (`CONFIG_BT=y`, HCI UART H4/BCSP, RFCOMM, BNEP, HIDP, LE), **nhưng không có `hci0`** (`/sys/class/bluetooth` trống): Amazon không dùng BlueZ.
- `CONFIG_UHID` và `CONFIG_INPUT_UINPUT` **tắt** → không tạo thiết bị input ảo được nếu không nạp thêm module.
- **Không có card ALSA nào** (`/proc/asound/cards` trống ở cả chế độ Amazon): máy không có codec/loa. Chỉ có module `snd-usb-audio`. ⇒ `aplay`/`/etc/asound.conf` **không bao giờ** dẫn ra tai nghe Bluetooth.

## 2. Stack của Amazon (trên máy)

```
app ──► libaudioClient / libmixerAPI ─┐
app ──► gst-launch-0.10 … ! mixersink ┴─► audiomgrd (mixer, shared memory)
                                              │  MixerOpenRec
                                              ▼
btfd (com.lab126.btfd) ──lipc──► btd (com.lab126.btd) ── SBC encode ──► bsa_server ──UART──► BCM4343W ──A2DP──► tai nghe
      ▲                                       │
      └──────── BTavrcpCommand ◄── AVRCP (Play/Pause/Vol từ tai nghe)
```

| Thành phần | Vai trò | Khởi động |
|---|---|---|
| `btfd` | "framework" BT: bật/tắt, ghép đôi, kết nối, popup, chế độ máy bay. LIPC `com.lab126.btfd` | upstart `start on started lab126`, respawn |
| `btd` | daemon BT thật: điều khiển BSA, A2DP source, AVRCP, GATT/BLE. LIPC `com.lab126.btd` | **chỉ do btfd bật theo yêu cầu** (`btd.conf` không có trigger) |
| `bsa_server` | stack Broadcom BSA (userspace), btd gọi: `bsa_server -d /dev/ttymxc2 -u /var/local/zbluetooth/ -p …0517.hcd -lpm` | do btd spawn |
| `audiomgrd` | mixer âm thanh trong shared memory | do btfd bật theo yêu cầu |
| `/var/local/zbluetooth/` | CSDL ghép đôi BSA (XML: remote devices, reconnect list) | **chưa tồn tại** ⇒ máy này chưa từng ghép đôi |
| `/var/local/system/bt_source_state.conf` | trạng thái nguồn âm (ASR / non-ASR) | — |

Thư viện: `libbsa`, `libbthal`, `libbtfdlib`, `libbtcli`, `libbtconnector`, `libaudioClient`, `libaudioShmbuffer`, `libmixerAPI`. Plugin GStreamer 0.10: `mixersink` (sink `audio/x-raw-int`, 1–2 kênh, mọi rate), `audiblesrc`, `ttssrc`.

### API phát âm thanh có sẵn

- **`libmixerAPI.so.1`**: `MixerOpenPlay`, `MixerGetBufPlay`, `MixerReleaseBufPlay`, `MixerPause/Resume/Flush/Drain/Stop/Close`, `MixerGetRate/GetNumCh/GetSampleSizeBits`, `MixerWaitTillAudioProcessed`, `MixerPing`. Chưa có header → phải dò chữ ký hàm.
- **`libaudioClient.so.1`** (bọc trên mixerAPI): `audio_initializeStream`, `audio_playWaveSamples`, `audio_playWaveFile` (chỉ WAV PCM), `audio_pause/resume/flush/drain/stopStream`, `audio_destroyStream`. `einkttsdaemon` dùng thư viện này.
- **GStreamer**: `gst-launch-0.10 filesrc location=x.wav ! wavparse ! audioconvert ! mixersink` (cần kiểm tra plugin `wavparse`/`audioconvert` có sẵn không — trong `/usr/lib/gstreamer-0.10` chỉ thấy `coreelements`, nên có thể phải dùng `fdsrc ! capsfilter caps=audio/x-raw-int,… ! mixersink`).

### LIPC

`com.lab126.btfd` (theo kindlemodding.org, mô tả còn TODO): `BTenable` (w, "true"/"false"), `BTstate` (r), `DiscoverA2DP`, `triggerBTscan`, `ListDiscovered`, `ListPaired`, `ListConnected` (hasharray), `Bond`, `Unbond`, `Connect`, `Disconnect`, `ensureBTconnection` (str), `PairUserConfirmation`, `BTconnectedDevName`, `BTflightMode`, `BLEenable/BLEdisable`, `hasNeverPaired`, `DumpStateInfo`, `logLevel`. Sự kiện: `BTstateChanged`, `BTavrcpCommand`, `btavConnected/btavDisconnected`, `btDiscoveryCompleted`, `btPairNumericPinToDisplay`.

`com.lab126.btd` (tên lấy từ `strings`, chưa thử): `TurnOnBluetooth`, `TurnOffBluetooth`, `Discover`, `DiscoverA2DP`, `CancelScan`, `ListDiscovered`, `ListPaired`, `ListConnected`, `Pair`, `CancelBond`, `Unpair`, `ConnectPaired`, `Disconnect`, `DisconnectAll`, `AutoConnect`, `SetDiscoverable`, `SetConnectable`, `BTSnoopEnable` (ghi `/mnt/us/bt_snoop_log`), `UpdateMetaData`, `UpdatePlayBackState`.

### Custom mode hiện tại

`system/custom-mode.sh` để `btfd` trong `STOP_TRY`; `post-stop` của btfd dừng luôn `audiomgrd`, `btd`, `asr`, `xasr`, `eink_ttsd`. Muốn có âm thanh phải bật lại btfd (và để nó kéo btd/audiomgrd). btfd gửi `preventScreenSaver` cho powerd — cần xem có xung đột với cơ chế ngủ của custom mode không.

## 3. Cộng đồng đã làm gì

- **kindle-hid-passthrough** (zampierilucas): bỏ qua stack Amazon, chạy **Google Bumble** (Python) trên UART; đợi `bsa_server` nạp firmware rồi **chiếm `/dev/ttymxc2`**. HID Classic + BLE, ghi ra `/dev/uhid` (mang theo `uhid.ko` cho kernel 8–10th gen). Đã chạy trên Kindle Basic 3: i.MX6SLL, kernel 4.1.15-lab126, BCM4343, `/dev/ttymxc2` — rất gần máy ta. Không nhắc tới Oasis 3. Khi chạy thì dịch vụ BT của Amazon không dùng được.
- **PR #247 của dự án trên (A2DP, chưa merge)**: dừng `audiomgrd`, giả `com.lab126.audiomgrd` trả `audioOutputConnected=1`, thay `gst-launch-0.10` bằng wrapper đổi `mixersink` → FIFO, rồi Bumble tự mã hoá SBC (44.1 kHz stereo, bitpool 35) và stream A2DP. Đã thử PW5SE/PW6SE. Lỗi gặp: link key cũ → AUTHENTICATION_FAILURE; FIFO không có reader thì bên ghi bị treo.
- **[audiobook.koplugin](https://github.com/stradichenko/audiobook.koplugin)** (v0.6.20, 2026-11; **AGPL-3.0** → chỉ học cách làm, không chép code). Đây là dự án **đã phát được âm thanh tự tạo ra tai nghe BT trên Kindle**, đầu-cuối, kiểm chứng trên PW5 và PW11 (AirPods Pro 3, Bose QC Ultra). Đọc code `btmanager.lua`, `kindle/gst-play.c`, `docs/AIRPODS_PRO3_KINDLE.md`:
  - Quản lý thiết bị hoàn toàn qua `com.lab126.btfd`: `lipc-set-prop … triggerBTscan 1`; `lipc-hash-prop … ListDiscovered|ListPaired|ListConnected` (mỗi mục mở đầu bằng `Hash Index:`, dòng `key = "value"` hoặc `key = (int)`); `Bond <MAC>` (firmware có thể hiện hộp thoại xác nhận); `Connect <MAC>` / `Disconnect <MAC>`; bật BT bằng `BTenable true` (máy không có Audible dùng `BTenable 1:1`). Tức là **không bắt buộc ghép đôi qua UI Amazon** (docs cũ của họ nói ngược lại, code mới hơn).
  - "Đã kết nối BT" chưa đủ: phải chờ `lipc-get-prop com.lab126.audiomgrd audioOutputConnected` = 1 (tuyến A2DP thật sự lên).
  - Trước khi phát: `lipc-set-prop com.lab126.audiomgrd setFocus Music`.
  - Pipeline: `filesrc|fdsrc ! audio/x-raw-int,rate=…,channels=…,width=16,depth=16,signed=true,endianness=1234 ! mixersink stream-type=Music sync=true`. Bắt buộc `stream-type=Music` (thiếu thì mixer không mở stream) và `sync=true` (mặc định false → syslog `MixerSink:Commit:in != out`, pipeline treo im lặng). Máy thường không có `wavparse` → tự bỏ header WAV, đưa PCM thô.
  - Ring buffer của audiomgrd sâu ~0,9 s: thêm ~1 s im lặng vào cuối, nếu không sẽ mất đuôi âm thanh khi EOS.
  - **audiomgrd tắt đường A2DP khi mixer rảnh**: pause lâu rồi play → im lặng. Cách chữa: khi pause vẫn phát *silence keepalive* vào mixersink; khi resume mà `audioOutputConnected`=0 thì `Disconnect`→`Connect` lại.
  - Âm lượng nút tai nghe chạy (qua audiomgrd); **Play/Pause trên tai nghe không tới app** dùng mixersink (PW11 không có `btui`, không có thiết bị input AVRCP). Oasis 3 **có** `/usr/bin/btui` và sự kiện `BTavrcpCommand` → đáng thử lại trên máy ta.
  - Họ chạy ffmpeg (bản build riêng) để giải mã → PCM rồi pipe vào `gst-launch-0.10 fdsrc … mixersink`. GStreamer 1.0 (firmware mới) dùng `audio/x-raw,format=S16LE` + `fdsrc do-timestamp=true`.
  - Lưu ý: PW5/PW11 khác chip với Oasis 3 (họ ghi "Bluedroid"; máy ta là Broadcom BSA), nhưng lớp LIPC `btfd`/`audiomgrd`/`mixersink` là chung của Amazon.
- **kindle-bt-pageturner**: lắng nghe `lipc-wait-event com.lab126.btfd BTavrcpCommand` (payload `1`/`0`) để lật trang bằng nút tai nghe; cần ghép đôi qua UI Amazon.
- **kindlebtcontroller.koplugin**: dùng `ace_bt_cli` (chỉ có trên máy MediaTek đời mới) + evdev; không áp dụng cho Oasis 3.
- **[KinAMP](https://github.com/kbarni/KinAMP)** (GPL-3.0, cập nhật 2026-08; trình phát nhạc + radio cho Kindle, app GTK2 riêng và plugin KOReader). Quan trọng vì nó **nhắm đúng các máy dùng `btfd`** — code ghi rõ máy đời 11 dùng `libace_bt` thay vì `btfd`, tức là cùng họ với Oasis 3 (đời 10).
  - Phát: miniaudio giải mã (MP3/FLAC/OGG/AAC/WAV) → FIFO `/tmp/kinamp_audio_pipe` S16LE stereo → `filesrc location=<fifo> ! audio/x-raw-int,endianness=1234,signed=true,width=16,depth=16,rate=<r>,channels=2 ! queue ! mixersink`. **Không** đặt `stream-type`/`sync` và **không** gọi `setFocus` — khác audiobook.koplugin; cần thử cả hai trên máy ta (gst-inspect của ta ghi `sync` mặc định `true`).
  - Bluetooth qua `com.lab126.btfd` (đã kiểm chứng trên máy theo comment trong `kinamp_bt.lua`): `BTenable` = `"1:1"` bật / `"0:1"` tắt (chuỗi); `BTstate` 1/0; `ListPaired`, `ListConnected` (hasharray, **tên khoá trong hash khác nhau giữa các firmware** → phải dò lúc chạy); `BTconnectedDevName`; `Connect`/`Disconnect <MAC>`. Sau khi bật radio, btfd thường tự nối lại thiết bị cuối.
  - **`ensureBTconnection` (int, `lipc-set-prop -i`)**: chặn việc Kindle tự ngắt thiết bị âm thanh rảnh sau **20 phút**. btfd **chỉ đọc cờ này khi radio vừa bật lên**, nên phải: đặt cờ khi radio đang tắt → bật radio. Đặt khi radio đang chạy thì vô tác dụng. Khi thoát app phải hạ cờ.
  - **[openlipc](https://github.com/Arkq/openlipc)** (MIT): header viết lại từ việc dịch ngược `liblipc.so` của Amazon — cho phép gọi LIPC trực tiếp (`LipcOpenNoName`, `LipcGet/SetIntProperty`, `LipcGet/SetStringProperty`, `LipcAccessHasharrayProperty`, `LipcSubscribeExt` để nghe sự kiện như `BTavrcpCommand`) thay vì gọi lệnh `lipc-*` như các app của ta đang làm (`settings/src/sys.rs`). Có thể viết binding Rust nhỏ theo header này.
  - Đo được: tiêu thụ 4–5 %/giờ khi tắt đèn và giảm làm mới màn hình.
- MobileRead (2020–2023): đã có người đề xuất `gst-launch … ! mixersink` và `MixerGetBufPlay` nhưng không kết luận; mplayer qua ALSA thì im lặng. audiobook.koplugin ở trên là chỗ đã giải quyết được.

## 4. Hai hướng cho dự án

**A. Dùng lại stack Amazon (đề xuất làm trước)** — ít code, giữ được ghép đôi/AVRCP/quản lý năng lượng của Amazon.
Đây chính là đường audiobook.koplugin đã chạy được trên PW5/PW11.
1. Ở custom mode: `start btfd`, theo dõi `/tmp/btfd.err`, `/tmp/btd.err`; `lipc-set-prop -i com.lab126.btfd ensureBTconnection 1` rồi `lipc-set-prop -s com.lab126.btfd BTenable 1:1` (thứ tự này theo KinAMP), chờ `BTstate` = 1.
2. Ghép đôi bằng LIPC: `triggerBTscan 1` → `lipc-hash-prop com.lab126.btfd ListDiscovered` → `Bond <MAC>` → `Connect <MAC>`. Nếu không được thì ghép đôi một lần trong UI Amazon. Kiểm tra `/var/local/zbluetooth/` xuất hiện.
3. Chờ `lipc-get-prop com.lab126.audiomgrd audioOutputConnected` = 1, rồi `lipc-set-prop com.lab126.audiomgrd setFocus Music`.
4. Thử phát `sample.wav` của Amazon (bỏ 44 byte header): `gst-launch-0.10 fdsrc ! audio/x-raw-int,rate=…,channels=…,width=16,depth=16,signed=true,endianness=1234 ! mixersink stream-type=Music sync=true`; nếu không ra tiếng, thử kiểu KinAMP (`! queue ! mixersink`, không `setFocus`). Đường dự phòng: `dlopen` `libaudioClient.so.1` gọi `audio_playWaveFile`.
5. Nếu chạy: trong app Audiobooks thay `aplay` bằng pipe PCM vào lệnh trên (thêm ~1 s im lặng cuối, keepalive im lặng khi pause, kết nối lại khi `audioOutputConnected` về 0); thử nút tai nghe qua sự kiện `BTavrcpCommand`.
   Rủi ro: btfd có thể đòi framework `lab126`/UI Amazon (popup ghép đôi), có thể giữ máy không ngủ; chữ ký hàm mixerAPI phải tự dò.

**B. Stack riêng trên UART** — kiểm soát hoàn toàn, nhưng nặng.
- Bumble (cần Python trên máy) như kindle-hid-passthrough, hoặc BlueZ: kernel đã có HCI UART H4, chỉ cần `hciattach/btattach` + nạp `.hcd` + `bluetoothd` + bluez-alsa (phải cross-compile; vẫn không có ALSA card nên bluez-alsa phải cung cấp PCM ảo).
- Mất toàn bộ dịch vụ BT của Amazon khi chạy; phải tự lo ghép đôi, lưu link key, LPM/tiết kiệm pin.

## 5. Câu hỏi còn mở

- Trên Oasis 3 FW 5.18.2, menu Bluetooth trong Settings có bật được ngoài VoiceView/Audible không?
- btfd/btd có chạy được khi framework `lab126` (UI Amazon) đã dừng không?
- `setFocus Music` + `stream-type=Music sync=true` đã được xác nhận trên PW5/PW11; chưa thử trên Oasis 3 (gst-inspect của ta bị cắt trước khi thấy thuộc tính `stream-type`).
- Rate mixer thực tế (asound.conf ghi 44100; PR #247 resample về 44100).
