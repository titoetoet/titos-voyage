#!/bin/sh
# probe.sh – dò phần cứng Kindle Oasis 2 cho bản port Tito. CHỈ ĐỌC, không đổi gì trên máy.
#   Từ scriptlet (documents/koa2-probe.sh) hoặc KUAL: ghi ra /mnt/us/koa2-probe.txt, cắm USB lấy file về.
#   Qua SSH: tools/probe-koa2.sh (in ra stdout, PC lưu vào probe/).
# Không in serial đầy đủ, MAC hay tên Wi-Fi: chỉ mã máy (ký tự 4–6 của serial).
# shellcheck disable=SC2016  # the commands are single-quoted on purpose: run by sh -c
export PATH="/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:$PATH"

probe() {
	s() { printf '\n===== %s\n' "$1"; sh -c "$1" 2>&1; }
	s 'cat /etc/prettyversion.txt; uname -a'
	s 'cut -c4-6 /proc/usid'
	# Soft-float: /lib/ld-linux.so.3; hard-float: /lib/ld-linux-armhf.so.3.
	s 'ls -l /lib/ld-linux* /lib/libc-*.so /lib/libc.so.6'
	s 'cat /proc/cpuinfo | head -n 20; free; df -h / /var/local /mnt/us /var'
	s 'cat /proc/bus/input/devices'
	s 'ls -l /dev/input /dev/input/by-path'
	s 'for f in /sys/class/graphics/fb0/bits_per_pixel /sys/class/graphics/fb0/rotate /sys/class/graphics/fb0/virtual_size /sys/class/graphics/fb0/name /sys/class/graphics/fb0/modes; do printf "%s = %s\n" "$f" "$(cat $f)"; done'
	s 'ls /sys/class/backlight; for d in /sys/class/backlight/*; do printf "%s: brightness=%s max=%s\n" "$d" "$(cat $d/brightness)" "$(cat $d/max_brightness)"; done'
	s 'ls /sys/class/power_supply; for d in /sys/class/power_supply/*; do echo "== $d"; for f in capacity status charging online; do [ -e "$d/$f" ] && printf "  %s = %s\n" "$f" "$(cat $d/$f)"; done; done'
	s 'for p in flIntensity flMaxIntensity flAuto alsLux currentAmberLevel screenSaverTimeout state; do printf "%s = " $p; lipc-get-prop com.lab126.powerd $p; done'
	s 'for p in driveModeState userstoreIsAvailable useUsbForNetwork; do printf "%s = " $p; lipc-get-prop com.lab126.volumd $p; done'
	s 'printf "frameworkStarted = "; lipc-get-prop com.lab126.kaf frameworkStarted; lipc-get-prop com.lab126.blanket load'
	s 'ls /sys/class/udc; for u in /sys/class/udc/*; do printf "%s state=%s\n" "$u" "$(cat $u/state)"; done; lsmod'
	s 'find /sys/devices -maxdepth 6 \( -iname "*cyttsp*" -o -iname "*max44009*" -o -iname "*bma*" -o -iname "*als*" \) 2>/dev/null | grep -v /power/ | head -n 40'
	s 'dmesg | grep -i -e cyttsp -e touch -e bma -e max44009 -e als -e mxc_epdc -e epdc -e waveform | head -n 60'
	s 'initctl list; ls /etc/upstart'
	s 'ls -l /usr/lib/libfreetype* /usr/lib/libharfbuzz* /usr/lib/libpng* /lib/libz* /usr/lib/libz* 2>&1'
	s 'for b in eips fbink lipc-get-prop lipc-set-prop lipc-wait-event lipc-probe sqlite3 dropbear sshd curl; do printf "%s: %s\n" $b "$(command -v $b)"; done'
	s 'ls -la /mnt/us /mnt/us/extensions /mnt/us/usbnet /mnt/us/mrpackages /var/local 2>&1'
	s 'ls -l /usr/bin/otaupd* /usr/bin/otav3* 2>&1; ls -la /etc/upstart/*jb* /etc/upstart/*hack* 2>&1'
	# Môi trường jailbreak (jb.sh / KPM) và khả năng USB networking cho SSH.
	s 'cat /mnt/us/documents/JAILBROKEN.txt; ls -la /var/local/kmc /var/local/kmc/* 2>&1 | head -n 60'
	s 'ls /lib/modules/*/kernel/drivers/usb/gadget 2>&1; find /lib/modules -name "*.ko" | grep -i -e ether -e rndis -e ecm -e gadget -e configfs | head -n 20'
	s 'zcat /proc/config.gz 2>/dev/null | grep -i -e USB_ETH -e USB_G_ -e CONFIGFS -e USB_F_ -e USB_LIBCOMPOSITE | head -n 40'
	s 'ifconfig -a 2>&1 | grep -e "^[a-z]" ; ls /sys/class/net; cat /etc/upstart/usbnet* 2>&1 | head -n 20'
	# SSH/USB net sẵn có của firmware (sshd.conf, usbnetd, ENABLE_USBNET) và công cụ của jb.sh.
	s 'cat /etc/upstart/sshd.conf /etc/upstart/usbnetd.conf /etc/upstart/usbnet-autostart.conf 2>&1'
	s 'ls -la /mnt/base-us 2>&1 | head -n 20; ls -l /usr/sbin/*ssh* /usr/bin/*ssh* /usr/sbin/dropbear* /usr/bin/dropbear* /usr/local/bin 2>&1'
	s 'find / -xdev \( -name "*dropbear*" -o -name "sshd*" -o -name "authorized_keys" \) 2>/dev/null | head -n 20'
	s 'ls -la /var/local/kmc/kindlepw2/bin /var/local/kmc/kindlepw2/lib; cat /var/local/kmc/sbin/kpm.sh /var/local/kmc/version'
	s 'ls /usr/local/bin /usr/sbin | grep -i -e usb -e net -e fqc | head -n 30'
	# Tên từng thiết bị input (gia tốc kế bma*, touch, nút lật trang gpio-keys).
	s 'for e in /sys/class/input/event*; do printf "%s %s\n" "${e##*/}" "$(cat $e/device/name)"; done'
}

if [ -t 1 ] || [ -n "$SSH_CONNECTION" ] || [ "$1" = --stdout ]; then
	probe
else
	OUT=/mnt/us/koa2-probe.txt
	probe > "$OUT" 2>&1
	command -v eips > /dev/null && eips 2 4 "Probe done: koa2-probe.txt in the Kindle drive" > /dev/null 2>&1
fi
