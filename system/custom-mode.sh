#!/bin/sh
# custom-mode.sh – tắt/bật service Amazon trên Kindle Oasis 3 (FW 5.18.2), có thể đảo ngược.
# Paperwhite 12 (FW 5.20.2.0.1, đo 2026-12-12): cùng các job và cùng "stop on" của lab126_gui/framework;
# dmld và btfd không có (tự bỏ qua, Bluetooth ở đó là acsbtfd/btmanagerd, giữ); bản vá KPP tự bỏ qua (md5 khác).
# Chỉ dùng stop/start của upstart, KHÔNG sửa hay xóa file hệ thống. Reboot là về trạng thái gốc.
# Mỗi quyết định có nguồn trong docs/services.md.
#
# Cách dùng (qua SSH, /mnt/us có thể noexec nên gọi bằng sh):
#   sh /mnt/us/custom/custom-mode.sh survey             # ghi thông tin máy ra file, không đổi gì
#   sh /mnt/us/custom/custom-mode.sh on [giây]          # tắt service; có [giây] thì tự bật lại sau N giây
#   sh /mnt/us/custom/custom-mode.sh confirm            # hủy hẹn giờ tự bật lại
#   sh /mnt/us/custom/custom-mode.sh off                # bật lại UI Amazon và những service đã tắt
#   sh /mnt/us/custom/custom-mode.sh status
#
# Danh sách có thể ghi đè trong /mnt/us/custom/custom-mode.conf (vd. bật STOP_TRY).

BASE=${CUSTOM_BASE:-/mnt/us/custom}
STATE=${CUSTOM_STATE:-/var/run/custom-mode}           # tmpfs: reboot là xóa sạch, không thể kẹt ở custom mode
STOPPED="$STATE/stopped.list"
REVERT_PID="$STATE/revert.pid"
HOLDER_PID="$STATE/holder.pid"
HOLDER="$BASE/kaf-holder.lua"
# Chạy từ bản dự phòng trong thư mục Titos (scripts/kindle/, khi /mnt/us/custom bị xoá hoặc /mnt/us
# stale): holder nằm cạnh script. Không có nó thì nút nguồn không đưa máy vào sleep được.
SELF_DIR=$(cd "$(dirname "$0")" 2>/dev/null && pwd)
if [ ! -f "$HOLDER" ] && [ -n "$SELF_DIR" ] && [ -f "$SELF_DIR/kaf-holder.lua" ]; then
    HOLDER=$SELF_DIR/kaf-holder.lua
fi
LOG="$BASE/custom-mode.log"
ESCAPE=${CUSTOM_ESCAPE:-/mnt/us/DISABLE_LAUNCHER}

# `stop lab126_gui` tự kéo theo (stanza "stop on", PrimitiveOS đo trên KOA3 5.18.2):
#   framework, pillow, kb, statusbar, splash, webreader, contentpackd, kfxreader, kfxview, kppmainapp,
#   whisperstore, progressivedownloads; qua framework: fastmetrics, juno-acs-helper, kmc, poll_daemons,
#   scanner, stored. Nên KHÔNG stop từng job này. X thì không dừng theo (và cũng không stop tay).
GUI=lab126_gui

# Service vẫn chạy sau khi GUI dừng. Có tiền lệ dừng trong KOReader (TOGGLED_SERVICES)
# và/hoặc Aristotle (takeover.sh). Job đã dừng theo GUI thì script tự bỏ qua.
STOP="todo tmd rcm archive otav3 otaupd stored scanner statusbar perfd dmld fastmetrics clickstream_logging"

# Không có tiền lệ trong KOReader/Aristotle (mức C, docs/services.md mục 3). Dừng từ 2026-12-04
# vì máy chỉ đọc EPUB: không cần TTS/VoiceView, Bluetooth, âm thanh, Alexa (minerva), Amazon cloud (ace*).
# Tất cả "start on started lab126/cmd" hoặc dbus_ready: không job nào tự lên lại khi framework dừng.
# Bỏ bớt bằng STOP_TRY="..." trong custom-mode.conf nếu có gì hỏng.
#   x: KHÔNG dừng – Xorg giữ fb0 và input (không độc quyền), PrimitiveOS giữ X.
#   demd, dpmd, stackdumpd: chưa rõ vai trò, giữ.
STOP_TRY="phd ttsorchestrator btfd playermgr playermgr_limit minerva_service minervad ace_messaging_service ace_eventmgr acedropboxd"

# Không bao giờ stop trực tiếp, kể cả khi lỡ ghi vào STOP.
# (kmc và poll_daemons vẫn dừng theo framework; đó là hành vi của chính upstart.)
KEEP="kmc sshd usbnet-autostart usbnetd powerd lipcd dbus volumd deviced cmd wifid wifim wifis
      dynconfig syslog logmgr cron poll_daemons lab126 kindle system cgroups zram_setup"

[ -f "$BASE/custom-mode.conf" ] && . "$BASE/custom-mode.conf"

mkdir -p "$STATE" "$BASE"

log() { echo "$(date '+%F %T') $*" | tee -a "$LOG"; }

is_running() { initctl status "$1" 2>/dev/null | grep -q 'start/'; }

# Framework của Amazon đã lên. Oasis, Paperwhite 12: job kppmainapp (Home là app riêng). Voyage
# (FW 5.13.6): không có job đó ("Unknown job"), Home là booklet trong framework (cvm): chờ sự kiện
# framework_ready mới (so với READY0, đếm trước khi start GUI) trong syslog. Không dùng activeApp của
# appmgrd: nó còn giữ app của lần trước, các job sau sẽ bị start trước khi framework ready.
has_kpp() { initctl status kppmainapp >/dev/null 2>&1; }
ready_events() { c=$(grep -c 'emiting_event:framework_ready' /var/log/messages 2>/dev/null); echo "${c:-0}"; }
gui_ready() {
    if has_kpp; then is_running kppmainapp
    else [ "$(ready_events)" -gt "${READY0:-0}" ] && is_running framework; fi
}
gui_up() { if has_kpp; then is_running kppmainapp; else is_running framework; fi; }
job_exists() { initctl status "$1" >/dev/null 2>&1; }

in_list() { # in_list tên "danh sách"
    for x in $2; do [ "$x" = "$1" ] && return 0; done
    return 1
}

# Thanh tiến trình trên màn hình (progress.sh, tools/progress-screens.py). Thiếu file thì thôi.
PROGRESS="$BASE/progress.sh"
progress() { [ -f "$PROGRESS" ] && sh "$PROGRESS" "$@"; }

screen() { # hiện chữ lên màn hình khi không còn GUI
    command -v eips >/dev/null 2>&1 || return 0
    progress active && return 0     # đang có thanh tiến trình (titos.sh): đừng xóa nó
    eips -c >/dev/null 2>&1
    eips 2 2 "$1" >/dev/null 2>&1
}

mem() { awk '/MemAvailable/ {a=$2} /SwapFree/ {s=$2} END {print "available=" a "K swapfree=" s "K"}' /proc/meminfo; }

wait_gone() { # wait_gone process giây
    i=0
    while pidof "$1" >/dev/null 2>&1 && [ $i -lt "$2" ]; do sleep 1; i=$((i + 1)); done
    ! pidof "$1" >/dev/null 2>&1
}

stop_job() {
    job=$1
    if in_list "$job" "$KEEP"; then log "bỏ qua $job (nằm trong KEEP)"; return; fi
    job_exists "$job" || { log "không có job $job"; return; }
    is_running "$job" || return 0
    if stop "$job" >/dev/null 2>&1; then
        echo "$job" >> "$STOPPED"; log "đã stop $job"
    else
        log "LỖI stop $job"
    fi
}

# powerd chỉ cho nút nguồn đưa máy vào sleep khi có ai giữ com.lab126.kaf frameworkStarted=1
# (PrimitiveOS test S2/S2b trên KOA3; KOReader làm tương tự). Không có nó: nút nguồn không phản hồi,
# Wi-Fi không lên lại sau khi wake.
holder_start() {
    if [ -f "$HOLDER_PID" ] && kill -0 "$(cat "$HOLDER_PID")" 2>/dev/null; then
        log "holder đã chạy sẵn (pid $(cat "$HOLDER_PID"))"; return
    fi
    # Bản chép trên tmpfs (cmd_on chép trước khi dừng GUI): trên Paperwhite 12, /mnt/us (FUSE fsp)
    # báo "Stale file handle" vài phút sau khi UI Amazon dừng, đúng lúc này (docs/pw12/PORT.md §7c).
    holder=$HOLDER
    [ -f "$STATE/kaf-holder.lua" ] && holder=$STATE/kaf-holder.lua
    if [ ! -f "$holder" ] || ! command -v lua >/dev/null 2>&1; then
        log "CẢNH BÁO: thiếu lua hoặc $holder → nút nguồn sẽ không sleep được"; return
    fi
    # Log không ghi được (cũng vì /mnt/us): holder vẫn phải chạy (một redirect lỗi thì lệnh không chạy).
    out=$LOG
    # `true`, không phải `:`: redirect lỗi trên builtin đặc biệt làm cả script thoát (ash của BusyBox
    # và bash đều vậy), tức là chết ngay ở đây, giữa lúc vào custom mode, đúng trường hợp này.
    { true >> "$LOG"; } 2>/dev/null || out=/dev/null
    lua "$holder" >> "$out" 2>&1 &
    echo $! > "$HOLDER_PID"
    log "holder frameworkStarted chạy (pid $!)"
}

# Phải dừng holder TRƯỚC khi start lab126_gui, nếu không framework báo
# "Duplicate service name (com.lab126.kaf)" (PrimitiveOS v0.1.8). TERM có thể bị bỏ qua → KILL.
holder_stop() {
    [ -f "$HOLDER_PID" ] || return 0
    hp=$(cat "$HOLDER_PID")
    kill "$hp" 2>/dev/null
    sleep 1
    kill -0 "$hp" 2>/dev/null && kill -KILL "$hp" 2>/dev/null
    rm -f "$HOLDER_PID"
    log "holder đã dừng"
}

# lipc-daemon có lúc bị treo sau một phiên không có framework; khi đó framework không bao giờ
# ready (chờ usid) và thư viện báo "application error" (PrimitiveOS v0.1.6).
lipcd_check() {
    if command -v timeout >/dev/null 2>&1; then
        timeout 5 lipc-get-prop com.lab126.system usid >/dev/null 2>&1 && return 0
    else
        lipc-get-prop com.lab126.system usid >/dev/null 2>&1 && return 0
    fi
    log "lipc-daemon không trả lời usid → restart lipcd"
    restart lipcd >/dev/null 2>&1 || { stop lipcd; start lipcd; } >/dev/null 2>&1
    sleep 2
}

cancel_revert() {
    [ -f "$REVERT_PID" ] || return 0
    kill "$(cat "$REVERT_PID")" 2>/dev/null
    rm -f "$REVERT_PID"
    log "đã hủy hẹn giờ tự bật lại"
}

# awesome (winmgr của Amazon) vẫn chạy cùng X khi GUI đã dừng. Lật máy là nó xoay framebuffer
# (fb0 rotate) rồi tô trắng cửa sổ Root đè lên Titos/Notes (đo trên KOA3 2026-12-05; orientationLock=U
# không chặn được). Tạm dừng nó bằng SIGSTOP như KOReader, SIGCONT khi trả lại UI Amazon.
awesome_pause() {
    pidof awesome >/dev/null 2>&1 || return 0
    # shellcheck disable=SC2046
    kill -STOP $(pidof awesome) && log "đã tạm dừng awesome (SIGSTOP)"
}
awesome_resume() {
    pidof awesome >/dev/null 2>&1 || return 0
    # shellcheck disable=SC2046
    kill -CONT $(pidof awesome) && log "awesome chạy tiếp (SIGCONT)"
    blanket_usb_clear
}

# Drive mode trong custom mode: blanket xin map cửa sổ "USB Drive Mode" (blanket-usb) nhưng awesome
# đang SIGSTOP, yêu cầu nằm chờ. Hết drive mode thì blanket không gỡ được nó; SIGCONT xong awesome mới
# map → màn hình USB của Amazon đè lên UI Amazon dù cáp đang ở SSH (đo trên KOA3 2026-12-05:
# drive mode lúc 10:58, hiện ra lúc 12:58 khi trả UI). Gỡ module usb là blanket hủy cửa sổ, nạp lại
# để drive mode trong UI Amazon vẫn có màn hình của nó. Bỏ qua khi đang ở drive mode thật.
blanket_usb_clear() {
    [ "$(lipc-get-prop com.lab126.volumd driveModeState 2>/dev/null)" = 0 ] || return 0
    case " $(lipc-get-prop com.lab126.blanket load 2>/dev/null) " in
        *" usb "*) ;;
        *) return 0 ;;
    esac
    sleep 1
    lipc-set-prop com.lab126.blanket unload usb 2>/dev/null
    sleep 1
    lipc-set-prop com.lab126.blanket load usb 2>/dev/null && log "đã nạp lại module usb của blanket"
}

# Máy chưa đăng ký (bị blacklist, không đăng ký được): mỗi lần mở Library, KPPMainApp hiện popup
# "Cloud Not Available". Bind-mount bản vá (tools/kpp-no-cloud-popup.py, chép lên bằng
# `mise run kindle:kpp-patch`) đè lên file gốc TRƯỚC khi start GUI. Không ghi gì vào /app, reboot là
# mất. Bản vá để trên ext3: bind từ /mnt/us sẽ giữ vfat bận, drive mode không unmount được.
# Chỉ mount khi file gốc đúng md5 5.18.2 (firmware khác thì offset sai). Tắt: tạo $KPP_PATCH_OFF.
# Gỡ tay khi máy đang chạy phải dùng `umount -l`: process do KPPMainApp sinh ra (titos.sh, kaf-holder…)
# thừa hưởng fd của file .hbc nên umount thường báo busy (đo 2026-12-05).
KPP_HBC=/app/KPPMainApp/js/KPPMainApp.js.hbc
KPP_PATCHED=/var/local/custom/KPPMainApp.js.hbc
KPP_ORIG_MD5=c0793a8803c4d76c01f6f59144377c62
KPP_PATCHED_MD5=e81045ce5eb7bc382095845c030d8d8e
KPP_PATCH_OFF=$BASE/NO_KPP_PATCH
kpp_patch_mount() {
    [ -f "$KPP_PATCHED" ] || return 0
    [ -f "$KPP_PATCH_OFF" ] && { log "có $KPP_PATCH_OFF → không vá popup cloud"; return 0; }
    grep -q " $KPP_HBC " /proc/mounts && return 0
    [ "$(md5sum "$KPP_HBC" | cut -d' ' -f1)" = "$KPP_ORIG_MD5" ] ||
        { log "CẢNH BÁO: $KPP_HBC khác md5 5.18.2 → không vá popup cloud"; return 0; }
    [ "$(md5sum "$KPP_PATCHED" | cut -d' ' -f1)" = "$KPP_PATCHED_MD5" ] ||
        { log "CẢNH BÁO: $KPP_PATCHED hỏng → không vá popup cloud"; return 0; }
    mount --bind "$KPP_PATCHED" "$KPP_HBC" && log "đã bind-mount bản vá popup cloud"
}

cmd_on() {
    if [ -f "$ESCAPE" ]; then
        log "có $ESCAPE → không làm gì"; exit 0
    fi
    # Danh sách còn job mà GUI đang chạy: lần `off` trước chưa bật lại được hết, không phải đang ở
    # custom mode. Giữ các job đó trong danh sách (lần `off` sau thử lại) rồi vào custom mode như thường.
    if [ -s "$STOPPED" ] && ! is_running "$GUI"; then
        log "đang ở custom mode rồi (xem $STOPPED)"; exit 1
    fi

    log "ON – trước: $(mem)"
    [ -s "$STOPPED" ] && log "còn từ lần off trước: $(tr '\n' ' ' < "$STOPPED")"
    touch "$STOPPED"
    # Holder chép sang tmpfs khi /mnt/us còn đọc được (xem holder_start).
    [ -f "$HOLDER" ] && cp -f "$HOLDER" "$STATE/kaf-holder.lua" 2>/dev/null

    # Dừng framework có thể gửi TERM cho process nó sinh ra (khi script được gọi từ thư viện).
    trap "" TERM
    if is_running "$GUI"; then
        stop "$GUI" >/dev/null 2>&1 && echo "$GUI" >> "$STOPPED" && log "đã stop $GUI"
        wait_gone cvm 30 || log "CẢNH BÁO: cvm vẫn chạy sau 30 giây"
    fi
    trap - TERM

    # Dừng framework làm boot actions chạy lại, thanh tiến trình của nó vẽ đè lên màn hình (PrimitiveOS).
    stop bootactions >/dev/null 2>&1
    killall -q -s KILL animator 2>/dev/null
    killall -q -s KILL BootActionsApplication 2>/dev/null

    for job in $STOP $STOP_TRY; do stop_job "$job"; done

    awesome_pause
    holder_start
    sleep 2
    log "ON – sau: $(mem)"
    screen "Custom mode. SSH: custom-mode.sh off"

    if [ -n "$1" ]; then
        # Xóa pid trước khi gọi off, để cancel_revert trong off không kill chính subshell này.
        ( sleep "$1"; rm -f "$REVERT_PID"; sh "$0" off ) >/dev/null 2>&1 &
        echo $! > "$REVERT_PID"
        log "sẽ tự bật lại sau $1 giây (chạy 'confirm' để giữ)"
    fi
}

# Màn hình về hướng dọc trước khi trả cho UI Amazon. Titos tự xoay về khi thoát (crates/ui/src/app.rs,
# chỉ khi đang ngang); đây là cho lúc nó chết giữa chừng. Dọc: fb0 rotate 0, Voyage 3 (panel nằm
# ngang; đo FW 5.13.6, 2026-12-21). Voyage không có cảm biến nghiêng, không ai xoay lại cho UI Amazon:
# về đúng 3, kể cả từ dọc lộn ngược. Máy khác: chỉ khi đang ngang, lộn ngược thì awesome lo.
FB_ROTATE=${CUSTOM_FB_ROTATE:-/sys/class/graphics/fb0/rotate}
fb_upright() {
    rot=$(cat "$FB_ROTATE" 2>/dev/null) || return 0
    m=${TITOS_MODEL:-}
    if [ -z "$m" ]; then
        for f in "$BASE/kindle-model.sh" /var/local/titos/scripts/kindle-model.sh; do
            [ -f "$f" ] || continue
            # shellcheck disable=SC1090
            . "$f" && m=$(kindle_model "${TITOS_USID:-/proc/usid}")
            break
        done
    fi
    case "$m" in
        kv|voyage|kindlevoyage) up=3; [ "$rot" = 3 ] && return 0 ;;
        *) up=0; [ $(( (rot - up) % 2 )) = 0 ] && return 0 ;;
    esac
    echo "$up" > "$FB_ROTATE" 2>/dev/null && log "fb0 rotate $rot → $up (dọc)" || log "LỖI: không đặt được fb0 rotate $up"
}

cmd_off() {
    cancel_revert
    if [ ! -s "$STOPPED" ]; then
        holder_stop
        awesome_resume
        log "không có gì để bật lại"; exit 0
    fi
    log "OFF – trước: $(mem)"
    fb_upright
    # Cả quá trình mất gần một phút (~12 giây chuẩn bị, ~40–56 giây framework): hiện thanh tiến trình.
    progress begin amazon
    progress stage 0 20 12 0 amazon-prep
    holder_stop
    awesome_resume
    lipcd_check

    # X phải có trước GUI.
    in_list x "$(cat "$STOPPED")" && { start x >/dev/null 2>&1; log "đã start x"; sleep 3; }
    kpp_patch_mount

    # KHÔNG start tay các job khác trước khi framework ready: stored bị start sớm được tính là một lần
    # restart, năm lần liên tiếp thì máy tự reboot (Aristotle takeover.sh). Nhiều job tự lên lại
    # theo framework_ready.
    READY0=$(ready_events)
    (cd / && start "$GUI") >/dev/null 2>&1
    log "đã start $GUI, chờ framework_ready (thường ~40 giây)…"
    # handover: Home của Amazon vẽ đè cả màn hình là thanh tự dừng.
    progress stage 20 98 42 1 amazon-gui
    i=0
    while ! gui_ready && [ $i -lt 120 ]; do sleep 2; i=$((i + 2)); done
    gui_ready && log "framework ready sau ~${i}s" || log "CẢNH BÁO: framework chưa ready sau 120s"
    progress end refresh

    # Job nào vẫn chưa lên lại thì mới start tay. Job không lên được thì giữ trong danh sách, để
    # lần `off` sau thử lại thay vì báo "không có gì để bật lại". GUI tính là lên khi kppmainapp chạy.
    left=$STOPPED.left
    # `true`, không phải `:` (xem holder_start): không ghi được thì vẫn phải đi tiếp.
    { true > "$left"; } 2>/dev/null
    while read -r job; do
        case $job in
            "$GUI") is_running "$GUI" && gui_up || echo "$job" >> "$left" ;;
            x) is_running x || echo "$job" >> "$left" ;;
            *)  is_running "$job" && continue
                if start "$job" >/dev/null 2>&1; then log "đã start $job"
                else log "LỖI start $job"; echo "$job" >> "$left"; fi ;;
        esac
    done < "$STOPPED"
    if [ -s "$left" ]; then
        mv -f "$left" "$STOPPED"
        log "OFF – CHƯA XONG, còn: $(tr '\n' ' ' < "$STOPPED")– chạy lại 'off' để thử tiếp"
        exit 1
    fi
    rm -f "$left" "$STOPPED"
    log "OFF – xong: $(mem)"
}

cmd_status() {
    if [ ! -s "$STOPPED" ]; then echo "custom mode: OFF"
    elif is_running "$GUI"; then echo "custom mode: OFF, còn job chưa bật lại được:"; cat "$STOPPED"
    else echo "custom mode: ON"; cat "$STOPPED"; fi
    [ -f "$REVERT_PID" ] && echo "hẹn giờ tự bật lại: pid $(cat "$REVERT_PID")"
    [ -f "$HOLDER_PID" ] && echo "holder: pid $(cat "$HOLDER_PID") – frameworkStarted=$(lipc-get-prop com.lab126.kaf frameworkStarted 2>/dev/null)"
    [ -f "$ESCAPE" ] && echo "có $ESCAPE"
    grep -q " $KPP_HBC " /proc/mounts && echo "bản vá popup cloud: đang bind-mount"
    for job in $GUI x framework poll_daemons $STOP $STOP_TRY; do
        printf '%-22s %s\n' "$job" "$(initctl status "$job" 2>/dev/null | cut -d' ' -f2 | tr -d ,)"
    done
    mem
}

cmd_survey() {
    out="$BASE/survey-$(date +%Y%m%d-%H%M%S).txt"
    {
        for c in "cat /etc/prettyversion.txt" "uname -a" "uptime" "free" "cat /proc/meminfo" "df -h" \
                 "initctl list" "ps -o pid,ppid,vsz,rss,args 2>/dev/null || ps" \
                 "grep -H -E '^(start|stop) on|respawn' /etc/upstart/*.conf" \
                 "lipc-get-prop com.lab126.kaf frameworkStarted" \
                 "ls /dev/input; cat /proc/bus/input/devices" "cat /proc/fb" "lsmod"; do
            echo "===== $c"
            sh -c "$c" 2>&1
        done
    } > "$out"
    log "survey → $out"
}

case "$1" in
    on)      cmd_on "$2" ;;
    off)     cmd_off ;;
    confirm) cancel_revert ;;
    status)  cmd_status ;;
    survey)  cmd_survey ;;
    *) sed -n '2,13p' "$0"; exit 1 ;;
esac
