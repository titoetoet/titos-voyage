#!/bin/sh
# probe-kindle.sh – dò phần cứng KOA3 qua SSH, CHỈ ĐỌC (không đổi trạng thái máy).
# Mục tiêu: cảm biến ánh sáng (ALS) và chế độ USB (volumd), cho Titos.
# Ý tưởng lấy từ device/probe/bin/probe.sh của Aristotle (AGPL-3.0).
#
#   tools/probe-kindle.sh [host]            # mặc định host = $KINDLE_HOST hoặc "kindle"
#   tools/probe-kindle.sh [host] watch-usb  # bắt đầu nghe sự kiện volumd/powerd 180 s, chạy nền trên máy
#   tools/probe-kindle.sh [host] fetch-usb  # lấy log sự kiện về (sau khi đã rút/cắm cáp)
#
# SSH đang chạy qua cáp USB, nên lúc rút/cắm cáp kết nối sẽ rớt. Vì vậy watch-usb
# chạy nền trên máy, ghi vào /var/tmp/titos-usb-watch.log (tmpfs, mất khi reboot).
# Đây là thứ duy nhất script ghi lên máy.
#
# Kết quả nằm ở probe/<thời điểm>/ (đã gitignore). Nó có serial, MAC, tên Wi-Fi,
# đừng chia sẻ nguyên văn.
set -eu

HOST=${1:-${KINDLE_HOST:-kindle}}
MODE=${2:-}
OUT="$(dirname "$0")/../probe/$(date -u '+%Y%m%dT%H%M%SZ')"

# Một kết nối SSH dùng chung (ControlMaster): mật khẩu chỉ hỏi một lần.
CTL="${XDG_RUNTIME_DIR:-/tmp}/probe-kindle-$$.sock"
# Lệnh trên máy cần PATH của hệ thống (lipc-*, mntus…).
REMOTE_PATH='export PATH=/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:$PATH;'

# run NAME 'lệnh shell trên máy'
run() {
	printf '$ %s\n' "$2" > "$OUT/$1.txt"
	ssh -S "$CTL" "$HOST" "$REMOTE_PATH $2" >> "$OUT/$1.txt" 2>&1 || printf '[exit %s]\n' "$?" >> "$OUT/$1.txt"
}

echo "Kết nối tới $HOST (nhập mật khẩu SSH của Kindle nếu được hỏi)…"
ssh -f -N -M -S "$CTL" -o ControlPersist=600 -o ConnectTimeout=5 "$HOST" || {
	echo "Không SSH được vào $HOST." >&2
	exit 1
}
trap 'ssh -S "$CTL" -O exit "$HOST" 2> /dev/null' EXIT
mkdir -p "$OUT"

run version 'cat /etc/prettyversion.txt; uname -a; ls /lib/libc-*.so /lib/libc.so.6 2>/dev/null'

# --- Paperwhite 12 (MTK) và máy khác: thứ Titos giả định ---------------------------
run device 'cat /proc/usid; echo; grep -e Hardware -e "model name" /proc/cpuinfo | sort -u; ls -l /lib/ld-linux*.so* 2>&1'
run display 'cat /sys/class/graphics/fb0/virtual_size /sys/class/graphics/fb0/bits_per_pixel /sys/class/graphics/fb0/stride /sys/class/graphics/fb0/rotate 2>&1; ls /sys/class/graphics/fb0/ 2>&1; ls -d /sys/devices/platform/*hwtcon* /sys/devices/platform/*epdc* 2>&1'
run input 'cat /proc/bus/input/devices; ls -l /dev/input/by-path/ 2>&1'
run light 'ls /sys/class/backlight/; for d in /sys/class/backlight/*; do printf "%s: %s / %s\n" "$d" "$(cat "$d/brightness")" "$(cat "$d/max_brightness")"; done; for p in flMaxIntensity flIntensity currentAmberLevel flAuto; do printf "%s = " $p; lipc-get-prop com.lab126.powerd $p 2>&1; done'
run power 'ls /sys/class/power_supply/; for d in /sys/class/power_supply/*; do echo "== $d"; for f in capacity status charging online present; do [ -f "$d/$f" ] && printf "%s = %s\n" "$f" "$(cat "$d/$f")"; done; done; ls /sys/class/udc/ 2>&1'

# --- Cảm biến ánh sáng -------------------------------------------------------
# KOReader đọc lipc com.lab126.powerd alsLux trên KOA3 (frontend/device/kindle/device.lua).
run als-lipc 'for p in alsLux flAuto flIntensity currentAmberLevel; do printf "%s = " $p; lipc-get-prop com.lab126.powerd $p 2>&1; done'
# Driver kiểu IIO hoặc input, chip I2C, và log kernel.
run als-iio 'ls -l /sys/bus/iio/devices/ 2>&1; for d in /sys/bus/iio/devices/*; do echo "== $d"; for f in "$d"/name "$d"/in_illuminance*; do [ -f "$f" ] && printf "%s = %s\n" "$f" "$(cat "$f" 2>/dev/null)"; done; done'
run als-max44009 'for d in /sys/devices/virtual/max44009_ctrl/*; do for f in "$d"/max44009_*; do printf "%s = %s\n" "$f" "$(cat "$f" 2>&1)"; done; done; ls -l /dev/als /dev/als1 2>&1'
run als-i2c 'for d in /sys/bus/i2c/devices/*; do printf "%s %s\n" "$d" "$(cat "$d/name" 2>/dev/null)"; done'
run als-input 'cat /proc/bus/input/devices'
run als-sysfs 'find /sys/devices /sys/class -maxdepth 6 \( -iname "*als*" -o -iname "*lux*" -o -iname "*illum*" -o -iname "*light*" \) 2>/dev/null | grep -v -e /power/ -e /subsystem | head -n 80'
run als-dmesg 'dmesg | grep -i -e als -e lux -e light -e illum -e opt3001 -e tsl -e apds -e si114 | head -n 60'

# --- USB / volumd ------------------------------------------------------------
run usb-volumd 'lipc-probe -v com.lab126.volumd 2>&1; for p in driveModeState userstoreIsAvailable useUsbForNetwork; do printf "%s = " $p; lipc-get-prop com.lab126.volumd $p 2>&1; done'
run usb-events 'cat /etc/lipc-daemon-events.conf 2>/dev/null | grep -i -A3 -e volumd -e usb | head -n 80'
run usb-mounts 'grep -e /mnt/us -e /mnt/base-us /proc/mounts; cat /etc/sysconfig/mntus 2>/dev/null; lsmod | grep -e g_mass_storage -e g_ether'

# --- powerd (ngủ khi không có framework) --------------------------------------
# Aristotle: powerd chỉ nhận nút nguồn khi frameworkStarted != 0 và blanket không còn module splash.
run powerd 'lipc-probe -v com.lab126.powerd 2>&1 | head -n 80; printf "frameworkStarted = "; lipc-get-prop com.lab126.kaf frameworkStarted 2>&1; lipc-get-prop com.lab126.blanket load 2>&1'

WATCH=/var/tmp/titos-usb-watch.log
case "$MODE" in
	watch-usb)
		# nohup: tiếp tục chạy khi kết nối SSH (qua cáp USB) rớt.
		ssh -S "$CTL" "$HOST" "$REMOTE_PATH nohup sh -c '
			for svc in com.lab126.volumd com.lab126.powerd; do
				lipc-wait-event -m \$svc \"*\" 2>&1 | while read -r l; do echo \"\$(date +%T) \$svc \$l\"; done &
			done; sleep 180; kill 0' > $WATCH 2>&1 < /dev/null &"
		echo "Đang nghe 180 s. Giờ hãy rút cáp, đợi ~10 s, cắm lại, chọn mount ổ trên PC rồi eject."
		echo "Sau đó, khi ping lại được máy: tools/probe-kindle.sh $HOST fetch-usb"
		;;
	fetch-usb)
		run usb-watch "cat $WATCH"
		;;
esac

echo "Xong: $OUT"
