-- kaf-holder.lua – giữ com.lab126.kaf frameworkStarted = 1 trong lúc framework Amazon đã dừng.
-- powerd chỉ đưa máy vào sleep khi nhấn nút nguồn nếu thấy "UI đang chạy" qua property này.
-- Cùng cách làm với KOReader (frameworkStopped) và PrimitiveOS (deploy/holder.lua, test trên KOA3 5.18.2).
-- Chạy bằng Lua có sẵn trên máy: /usr/bin/lua + /usr/lib/lua/liblipclua.so.
-- custom-mode.sh khởi động file này khi `on` và kill nó khi `off` (trước khi start lab126_gui).
package.cpath = "/usr/lib/lua/?.so;" .. package.cpath
local lipc = require("liblipclua")
local h = lipc.init("com.lab126.kaf")
if not h then
    io.stderr:write("kaf-holder: không lấy được lipc handle\n")
    os.exit(1)
end
local prop = h:register_int_property("frameworkStarted", "r")
prop.value = 1
io.write("kaf-holder: frameworkStarted = 1\n")
io.flush()
-- Chỉ cần sống tiếp (lipc phục vụ property ở thread riêng: trước đây main thread cũng
-- chỉ nằm chờ trong os.execute). Chặn mãi trên một FIFO mà chính mình giữ đầu ghi
-- (mở "r+" = O_RDWR không chặn, read không bao giờ gặp EOF): không sinh process nào nữa,
-- SIGTERM/SIGKILL của custom-mode.sh vẫn giết được ngay. Đường dẫn bị xóa sau khi mở.
local fifo = "/tmp/kaf-holder.fifo"
os.remove(fifo)
os.execute("mkfifo " .. fifo .. " 2>/dev/null")
local f = io.open(fifo, "r+")
os.remove(fifo)
if f then
    f:read(1)
end
-- Dự phòng (không tạo được FIFO): ngủ thật dài. stdin/stdout/stderr của `sleep` không trỏ
-- vào log trên /mnt/us, để nếu holder bị kill thì `sleep` mồ côi không giữ /mnt/us
-- (chặn umount khi vào USB drive mode).
io.write("kaf-holder: không chặn được trên FIFO, dùng sleep\n")
io.flush()
while true do
    os.execute("sleep 86400 </dev/null >/dev/null 2>&1")
end
