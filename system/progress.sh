#!/bin/sh
# progress.sh – thanh tiến trình trên màn hình e-ink trong lúc chuyển giữa UI Amazon và Titos.
# Về UI Amazon mất gần một phút (framework khởi động ~40–56 giây, đo trên KOA3 2026-12-05), trong
# lúc đó màn hình đứng yên như treo máy. Script vẽ một màn hình (tools/progress-screens.py) và một
# tiến trình nền tô thanh mỗi giây.
#
#   sh progress.sh begin amazon|titos                 vẽ màn hình, chạy tiến trình nền
#   sh progress.sh stage LO HI GIÂY [handover] [tên] một giai đoạn: thanh đi từ LO tới gần HI % trong
#                                                    khoảng GIÂY giây (có [tên] thì dùng thời gian
#                                                    đo được ở những lần trước)
#   sh progress.sh end [refresh]                     100 %, dừng; refresh: bắt X vẽ lại (xrefresh)
#   sh progress.sh active                            exit 0 khi đang hiện
#
# Không có mốc nào trong lúc framework khởi động (cvm chạy ~36 giây không đổi job nào), nên phần
# trăm là ước lượng theo thời gian: tới 90 % của giai đoạn sau GIÂY giây, rồi nhích chậm dần, không
# bao giờ chạm HI trước khi giai đoạn sau bắt đầu. Thời gian thật của mỗi giai đoạn có tên được ghi
# lại ($TIMES) để lần sau ước lượng sát hơn.
#
# "handover": giai đoạn cuối, khi UI tiếp theo sẽ tự vẽ cả màn hình (Home của Amazon, Titos). Tiến
# trình nền đọc lại hai điểm của màn hình trong fb0; một điểm bị vẽ đè là nó dừng, không vẽ đè
# lại lên Home/Titos. Ngoài handover thì bị vẽ đè là vẽ lại (awesome tô trắng Root khi chạy tiếp…).
# eips vẽ thẳng vào fb0, X không biết: `end refresh` gọi xrefresh để UI Amazon vẽ lại phần bị che.
# Chỉ gọi xrefresh khi UI Amazon đang chạy: trong custom mode X sẽ tô Root đè lên Titos.

BASE=${CUSTOM_BASE:-/mnt/us/custom}
STATE=${CUSTOM_STATE:-/var/run/custom-mode}
DIR=$(dirname "$0")/progress
PID=$STATE/progress.pid
STAGE=$STATE/progress.stage        # lo hi giây handover bắt_đầu tên
HANDED=$STATE/progress.handover    # có file này: UI tiếp theo đã vẽ đè, không cần xrefresh
TIMES=$BASE/progress.times         # tên giây – thời gian đo được, trung bình trượt
FB=/sys/class/graphics/fb0
# Tiến trình nền tự thoát sau chừng này giây dù không ai gọi end.
TIMEOUT=240

mkdir -p "$STATE"

now() { date +%s; }

ticker_alive() { [ -f "$PID" ] && kill -0 "$(cat "$PID")" 2>/dev/null; }

gui_running() { initctl status lab126_gui 2>/dev/null | grep -q 'start/'; }

# learned tên mặc_định: thời gian đã đo cho giai đoạn này, không có thì mặc định.
learned() {
    [ -n "$1" ] && [ -f "$TIMES" ] && v=$(awk -v n="$1" '$1 == n {print $2}' "$TIMES") &&
        [ -n "$v" ] && [ "$v" -gt 0 ] 2>/dev/null && { echo "$v"; return; }
    echo "$2"
}

# learn tên giây: trung bình trượt (2 phần cũ, 1 phần mới), bỏ qua số đo vô lý.
learn() {
    [ -n "$1" ] && [ "$2" -gt 0 ] && [ "$2" -lt 200 ] || return 0
    old=$(learned "$1" "")
    new=$2
    [ -n "$old" ] && new=$(( (old * 2 + $2 + 1) / 3 ))
    { [ -f "$TIMES" ] && awk -v n="$1" '$1 != n' "$TIMES"; echo "$1 $new"; } > "$TIMES.new" &&
        mv "$TIMES.new" "$TIMES"
}

# Giai đoạn đang chạy kết thúc: ghi lại nó đã mất bao lâu.
learn_current() {
    [ -f "$STAGE" ] || return 0
    read -r _lo _hi _secs _ho start name < "$STAGE" || return 0
    [ -n "$name" ] && learn "$name" $(( $(now) - start ))
}

write_stage() { # lo hi giây handover tên
    echo "$1 $2 $3 $4 $(now) $5" > "$STAGE.new" && mv "$STAGE.new" "$STAGE"
}

# ---------------------------------------------------------------- vẽ (tiến trình nền)

# shellcheck disable=SC2120  # $1… come from the set -- below
layout() {
    ROT=$(cat "$FB/rotate" 2>/dev/null)
    case "$ROT" in
        1|3) ORIENT=landscape ;;
        *) ORIENT=portrait ;;
    esac
    # TRACK_PORTRAIT_AMAZON, SENT_LANDSCAPE_TITOS…: tools/progress-screens.py.
    # shellcheck disable=SC1091
    . "$DIR/layout.sh"
    k=$(echo "${ORIENT}_$KIND" | tr a-z A-Z)
    eval "set -- \$TRACK_$k \$SENT_$k \$DIGITS_$k"
    TX=$1; TY=$2; TW=$3; TH=$4
    # Hai điểm canh: cuối rãnh của thanh (thanh chỉ tô tới đó ở 100 %) và một chỗ tối của hình.
    S1X=$((TX + TW - 3)); S1Y=$((TY + TH / 2))
    S2X=$5; S2Y=$6
    # Chữ số: chỗ ô đầu, bộ hình (m-…, l-…) và bề rộng một ô.
    DX=$7; DY=$8; GSET=$9; GLYPH_W=${10}
}

# pixel x y: độ xám của một điểm trong fb0 (theo hướng đang xoay, có tính pan).
pixel() {
    stride=$(cat "$FB/stride" 2>/dev/null)
    yoff=$(cut -d, -f2 "$FB/pan" 2>/dev/null)
    dd if=/dev/fb0 bs=1 skip=$(( ($2 + ${yoff:-0}) * ${stride:-1280} + $1 )) count=1 2>/dev/null |
        od -An -tu1 | tr -d ' \n'
}

# Màn hình còn nguyên khi cả hai điểm canh chưa bị vẽ đè. Một điểm đổi là đủ để coi như UI sau
# đã vẽ: thà dừng sớm còn hơn vẽ số phần trăm đè lên Titos.
intact() { [ "$(pixel $S1X $S1Y)" = "$E1" ] && [ "$(pixel $S2X $S2Y)" = "$E2" ]; }

draw_fill() { # tô thanh tới $1 %, chỉ phần mới
    w=$((TW * $1 / 100))
    [ "$w" -gt "$FILLED" ] || return 0
    eips -d l=0,w=$((w - FILLED)),h=$TH -x $((TX + FILLED)) -y $TY -w du >/dev/null 2>&1
    FILLED=$w
}

draw_digits() { # "  7%", " 42%", "100%": chỉ vẽ lại ô nào đổi
    p=$1
    c1=blank; c2=blank; c3=d$((p % 10))
    [ "$p" -ge 10 ] && c2=d$((p / 10 % 10))
    [ "$p" -ge 100 ] && c1=d$((p / 100))
    new="$c1 $c2 $c3 pct"
    # shellcheck disable=SC2086
    set -- $CELLS
    i=0
    for c in $new; do
        [ "$c" = "${1:-}" ] || eips -g "$DIR/$GSET-$c.png" -x $((DX + i * GLYPH_W)) -y $DY >/dev/null 2>&1
        [ $# -gt 0 ] && shift
        i=$((i + 1))
    done
    CELLS=$new
}

draw_screen() {
    layout
    eips -g "$DIR/$ORIENT-$KIND.png" -f >/dev/null 2>&1
    FILLED=0; CELLS=
    [ "$SHOWN" -gt 0 ] && { draw_fill "$SHOWN"; draw_digits "$SHOWN"; }
    E1=$(pixel $S1X $S1Y); E2=$(pixel $S2X $S2Y)
    DRAWN_ROT=$ROT
    LAST_DRAW=$(now)
}

ticker() {
    KIND=$1
    SHOWN=0
    T0=$(now)
    draw_screen
    while :; do
        t=$(now)
        if [ $((t - T0)) -gt $TIMEOUT ]; then
            gui_running && pidof KPPMainApp >/dev/null 2>&1 && DISPLAY=:0 xrefresh 2>/dev/null
            break
        fi
        read -r lo hi secs handover start _name < "$STAGE" 2>/dev/null || break

        if [ "$(cat "$FB/rotate" 2>/dev/null)" != "$DRAWN_ROT" ]; then
            draw_screen
        elif ! intact; then
            if [ "$handover" = 1 ]; then
                learn_current
                : > "$HANDED"
                rm -f "$STAGE"
                break
            fi
            # Đừng nháy cả màn hình mỗi giây nếu UI Amazon còn đang vẽ.
            [ $((t - LAST_DRAW)) -ge 3 ] && draw_screen
        fi

        el=$((t - start))
        if [ "$el" -lt "$secs" ]; then
            permille=$((900 * el / secs))
        else
            permille=$((900 + 100 * (el - secs) / (el + 1)))
        fi
        pct=$((lo + (hi - lo) * permille / 1000))
        [ "$lo" -ge 100 ] && pct=100
        [ "$pct" -lt "$SHOWN" ] && pct=$SHOWN
        if [ "$pct" -ne "$SHOWN" ] || [ -z "$CELLS" ]; then
            draw_fill "$pct"
            draw_digits "$pct"
            SHOWN=$pct
        fi
        [ "$lo" -ge 100 ] && break
        sleep 1
    done
    [ "$(cat "$PID" 2>/dev/null)" = "$$" ] && rm -f "$PID"
}

# ---------------------------------------------------------------- lệnh

stop_ticker() {
    ticker_alive || { rm -f "$PID"; return 0; }
    tp=$(cat "$PID")
    kill "$tp" 2>/dev/null
    rm -f "$PID"
}

cmd_begin() {
    command -v eips >/dev/null 2>&1 || return 0
    [ -f "$DIR/portrait-$1.png" ] && [ -f "$DIR/layout.sh" ] || return 0
    stop_ticker
    rm -f "$HANDED"
    write_stage 0 0 1 0 ""
    setsid sh "$0" ticker "$1" >/dev/null 2>&1 </dev/null &
    echo $! > "$PID"
}

cmd_stage() { # lo hi giây [handover] [tên]
    ticker_alive || return 0
    learn_current
    write_stage "$1" "$2" "$(learned "$5" "$3")" "${4:-0}" "$5"
}

cmd_end() {
    if ticker_alive; then
        learn_current
        write_stage 100 100 1 0 ""
        tp=$(cat "$PID")
        i=0
        while kill -0 "$tp" 2>/dev/null && [ $i -lt 5 ]; do sleep 1; i=$((i + 1)); done
        stop_ticker
    fi
    if [ "$1" = refresh ] && [ -f "$STAGE" ] && [ ! -f "$HANDED" ] && gui_running; then
        DISPLAY=:0 xrefresh 2>/dev/null
    fi
    rm -f "$STAGE" "$HANDED"
}

case "$1" in
    begin)  cmd_begin "$2" ;;
    stage)  shift; cmd_stage "$@" ;;
    end)    cmd_end "$2" ;;
    active) ticker_alive ;;
    ticker) echo $$ > "$PID"; ticker "$2" ;;
    *) sed -n '2,13p' "$0"; exit 1 ;;
esac
