#! /bin/sh
# power-diag.sh – why the battery goes: what keeps the Kindle awake, the radios, the sleeps.
# Read-only, but for its own snapshot file (/var/local/titos/power-diag.last): run it once at
# night and again in the morning, and the second report says what happened in between (battery
# lost, suspends done or failed, what woke the Kindle up, which interrupts came).
#
#   KUAL → Titos → Battery diagnosis   writes /mnt/us/power-diag.txt (take it over USB)
#   tools/power-diag.sh [host]         over SSH, saved on the PC in probe/
#   sh /var/local/titos/scripts/power-diag.sh --stdout
#
# No serial, MAC address or network name: only the model code (characters 4–6 of the serial).
# shellcheck disable=SC2016  # the commands are single-quoted on purpose: run by sh -c
export PATH="/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:$PATH"

DIR=${POWER_DIR:-/var/local/titos}
LAST=$DIR/power-diag.last
NOW_FILE=/tmp/power-diag.$$.now
OUT=/mnt/us/power-diag.txt

s() { printf '\n===== %s\n' "$1"; sh -c "$1" 2>&1; }

battery() {
	for d in /sys/class/power_supply/max77796-battery /sys/class/power_supply/bd71827_bat ; do
		[ -r "$d/capacity" ] && { cat "$d/capacity"; return; }
	done
	lipc-get-prop com.lab126.powerd battLevel 2> /dev/null || echo 0
}

# "Success" suspends: debugfs' suspend_stats (kernel 3.x/4.x), or /sys/power/suspend_stats.
suspend_success() {
	if [ -r /sys/kernel/debug/suspend_stats ] ; then
		sed -n 's/^success: *//p' /sys/kernel/debug/suspend_stats
	elif [ -r /sys/power/suspend_stats/success ] ; then
		cat /sys/power/suspend_stats/success
	fi
}

suspend_fail() {
	if [ -r /sys/kernel/debug/suspend_stats ] ; then
		sed -n 's/^fail: *//p' /sys/kernel/debug/suspend_stats
	elif [ -r /sys/power/suspend_stats/fail ] ; then
		cat /sys/power/suspend_stats/fail
	fi
}

# A snapshot: `key value` lines, then the interrupts (`irq:<n> <total> <name>`) and the wakeup
# sources (`ws:<name> <wakeup count>`).
snapshot() {
	echo "epoch $(date +%s)"
	echo "battery $(battery)"
	echo "uptime $(cut -d ' ' -f 1 /proc/uptime | cut -d . -f 1)"
	echo "wakeup_count $(cat /sys/power/wakeup_count 2> /dev/null)"
	echo "suspend_success $(suspend_success)"
	echo "suspend_fail $(suspend_fail)"
	# CPU0, CPU1…: the total of each line's per-CPU columns.
	awk 'NR == 1 { n = NF; next }
	     { t = 0; for (i = 2; i <= n + 1 && i <= NF; i++) if ($i ~ /^[0-9]+$/) t += $i;
	       name = ""; for (i = n + 2; i <= NF; i++) name = name " " $i;
	       sub(/:$/, "", $1); printf "irq:%s %d%s\n", $1, t, name }' /proc/interrupts 2> /dev/null
	if [ -r /sys/kernel/debug/wakeup_sources ] ; then
		awk 'NR > 1 && $4 > 0 { printf "ws:%s %d\n", $1, $4 }' /sys/kernel/debug/wakeup_sources
	fi
}

# What changed since the last run: $1 the last snapshot, $2 this one.
compare() {
	awk '
	FNR == NR { old[$1] = $2; next }
	{ new[$1] = $2 }
	END {
		dt = new["epoch"] - old["epoch"]
		if (dt <= 0) { print "the last snapshot is not older: the clock changed?"; exit }
		db = old["battery"] - new["battery"]
		printf "since the last run: %.1f h, battery %d%% -> %d%%", dt / 3600, old["battery"], new["battery"]
		if (dt >= 600 && db > 0) printf " (%.2f%%/h)", db * 3600 / dt
		printf "\n"
		if (new["uptime"] < old["uptime"]) print "the Kindle restarted in between: the counters below started again"
		printf "suspends that worked: %d, failed: %d\n", new["suspend_success"] - old["suspend_success"], new["suspend_fail"] - old["suspend_fail"]
		printf "wakeup events (wakeup_count): %d\n", new["wakeup_count"] - old["wakeup_count"]
	}' "$1" "$2"
	echo
	echo "interrupts in between, the most first (a night asleep should show few):"
	delta irq "$1" "$2"
	echo
	echo "wakeup sources that fired in between (what woke it up or held it awake):"
	delta ws "$1" "$2"
}

# The `$1:` lines of the snapshots $2 (old) and $3 (new) that grew: by how much, the most first.
delta() {
	awk -v p="$1:" '
	index($1, p) != 1 { next }
	FNR == NR { old[$1] = $2; next }
	{ d = $2 - old[$1]; if (d <= 0) next
	  rest = ""; for (i = 3; i <= NF; i++) rest = rest " " $i
	  printf "%12d  %s%s\n", d, substr($1, length(p) + 1), rest }' "$2" "$3" | sort -rn | head -n 20
}

report() {
	echo "power-diag $(date '+%Y-%m-%d %H:%M:%S %Z')"
	s 'cat /etc/prettyversion.txt 2> /dev/null; cut -c4-6 /proc/usid; cat '"$DIR"'/VERSION 2> /dev/null; uptime'

	snapshot > "$NOW_FILE"
	printf '\n===== since the last run\n'
	if [ -s "$LAST" ] ; then
		compare "$LAST" "$NOW_FILE"
	else
		echo "first run: run it again later (in the morning, after a night asleep) to see what happened in between"
	fi

	s 'for d in /sys/class/power_supply/*; do echo "== ${d##*/}"; for f in capacity status online present voltage_now current_now current_avg charge_now charge_full charge_full_design cycle_count temp health; do [ -r "$d/$f" ] && printf "  %s = %s\n" $f "$(cat $d/$f)"; done; done'
	s 'for p in state battLevel flIntensity flAuto preventScreenSaver screenSaverTimeout deferSuspend rtcWakeup; do printf "%s = %s\n" $p "$(lipc-get-prop com.lab126.powerd $p 2> /dev/null)"; done'
	# The radios: Wi-Fi (on = cmState other than NA), Bluetooth.
	s 'printf "wirelessEnable = %s\n" "$(lipc-get-prop com.lab126.cmd wirelessEnable)"; printf "wifid cmState = %s\n" "$(lipc-get-prop com.lab126.wifid cmState)"; ifconfig wlan0 2> /dev/null | grep -e UP -e "RX bytes" | sed "s/HWaddr.*//"; printf "btfd running: "; pidof btfd > /dev/null && echo yes || echo no; printf "BTstate = %s\n" "$(lipc-get-prop com.lab126.btfd BTstate 2> /dev/null)"'
	# What Titos keeps: SSH over Wi-Fi chosen, the USB hold (no suspend), Wi-Fi off for the night.
	s 'for f in /var/local/usb-ssh/wifi /tmp/usb-ssh-awake /tmp/power-watch-wifi-slept /tmp/power-watch.pid; do [ -e "$f" ] && echo "there: $f" || echo "not there: $f"; done; echo "power.conf:"; cat '"$DIR"'/power.conf 2> /dev/null'
	s 'cat /sys/class/udc/*/state 2> /dev/null; printf "useUsbForNetwork = %s, driveModeState = %s\n" "$(lipc-get-prop com.lab126.volumd useUsbForNetwork)" "$(lipc-get-prop com.lab126.volumd driveModeState)"'
	# The CPU: who uses it now, and Titos' watchers.
	s 'top -b -n 1 2> /dev/null | head -n 25'
	s 'ps 2> /dev/null | grep -e power-watch -e usb-ssh -e lipc-wait-event -e dropbear -e titos -e wifi-transfer -e audiobooks | grep -v grep'
	s 'cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor /sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq 2> /dev/null; cat /sys/devices/system/cpu/online'
	# Devices allowed to wake the Kindle from a suspend (the accelerometer among them?).
	s 'for e in /sys/class/input/event*; do printf "%s %s: wakeup %s\n" "${e##*/}" "$(cat $e/device/name)" "$(cat $e/device/power/wakeup 2> /dev/null || cat $e/device/device/power/wakeup 2> /dev/null || echo -)"; done'
	s 'find /sys/devices -path "*/power/wakeup" 2> /dev/null | while read -r f; do [ "$(cat "$f" 2> /dev/null)" = enabled ] && echo "${f%/power/wakeup}"; done | head -n 40'
	s 'cat /sys/kernel/debug/suspend_stats 2> /dev/null || ls /sys/power; cat /sys/power/state /sys/power/wakeup_count 2> /dev/null'
	# The wakeup sources by time held awake (debugfs, when mounted).
	s '[ -r /sys/kernel/debug/wakeup_sources ] && { head -n 1 /sys/kernel/debug/wakeup_sources; tail -n +2 /sys/kernel/debug/wakeup_sources | sort -k 7 -rn | head -n 20; } || echo "no /sys/kernel/debug/wakeup_sources (debugfs not mounted)"'
	s 'cat /proc/interrupts'
	s 'dmesg | grep -i -e "PM:" -e suspend -e resume -e wakeup -e "wake up" | tail -n 60'
	# Titos' own logs: the sleeps (battery.log: epoch sleep|wake % charging), powerd's events.
	s 'tail -n 60 '"$DIR"'/battery.log'
	s 'awk '\''$2 == "sleep" { t = $1; b = $3; c = $4; next } $2 == "wake" && t && !c && !$4 && $1 - t >= 1800 { printf "%s %s  %5.1f h asleep  %3d%% -> %3d%%  %.2f%%/h\n", $5, $6, ($1 - t) / 3600, b, $3, (b - $3) * 3600 / ($1 - t) } { t = 0 }'\'' '"$DIR"'/battery.log | tail -n 30'
	s 'grep -e "power-watch" -e "powerd:" -e "lipc-wait-event" -e "Input device" '"$DIR"'/info.log | tail -n 60'
	s 'tail -n 30 '"$DIR"'/usb-ssh.log'

	cp -f "$NOW_FILE" "$LAST" 2> /dev/null
	rm -f "$NOW_FILE"
}

if [ -t 1 ] || [ -n "$SSH_CONNECTION" ] || [ "$1" = --stdout ] ; then
	report
else
	command -v eips > /dev/null && eips 2 4 "Battery diagnosis: a few seconds..." > /dev/null 2>&1
	report > "$OUT" 2>&1
	sync
	command -v eips > /dev/null && eips 2 5 "Done: power-diag.txt in the Kindle drive" > /dev/null 2>&1
fi
