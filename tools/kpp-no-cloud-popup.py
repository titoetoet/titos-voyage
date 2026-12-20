#!/usr/bin/env python3
"""Vá KPPMainApp.js.hbc (FW 5.18.2) để Library không hiện popup "Cloud Not Available".

Máy chưa đăng ký (và không đăng ký được vì bị blacklist): mỗi lần mở Library, componentDidMount/
componentDidUpdate gọi invokeDeviceNotRegisteredDialog() → popup "You must register your Kindle…".
Vá: 4 byte đầu của hàm đó thành `LoadConstUndefined r0; Ret r0` (opcode Hermes v84: 0x70, 0x58),
rồi tính lại SHA1 20 byte cuối file. Cách làm theo github.com/Schweik7/kindle-tweaks (FW 5.15.1.1).

Trên 5.18.2 có HAI hàm cùng tên (tìm bằng hermes-dec, 2026-12-05):
  #8912 @0x22B4F0: module có chuỗi library.dialog.error.cloud_not_available.*; gọi từ
         componentDidMount/componentDidUpdate của Library, kết quả bị bỏ qua → vá hàm này.
  #7025 @0x1E3B92: module hộp thoại Notebook (invokeCannotDeleteNotebookDialog…); nơi gọi dùng
         `.catch()` trên kết quả → KHÔNG vá (trả undefined sẽ lỗi). Vá nhầm hàm này thì popup vẫn còn.
File gốc khác md5 (firmware khác) thì từ chối: phải dò lại offset bằng hermes-dec.

Không ghi vào /app: custom-mode.sh bind-mount bản vá lúc trả UI Amazon, reboot là mất.

Cách dùng: kpp-no-cloud-popup.py <file gốc> <file vá>
"""
import hashlib
import sys

ORIG_MD5 = "c0793a8803c4d76c01f6f59144377c62"  # KOA3 5.18.2
PATCHED_MD5 = "e81045ce5eb7bc382095845c030d8d8e"
OFFSET = 0x22B4F0
OLD = bytes.fromhex("2700002c")  # GetEnvironment r0, 0; LoadFromEnvironment…
NEW = bytes.fromhex("70005800")  # LoadConstUndefined r0; Ret r0


def main() -> None:
    src, dst = sys.argv[1], sys.argv[2]
    data = bytearray(open(src, "rb").read())
    md5 = hashlib.md5(data).hexdigest()
    if md5 != ORIG_MD5:
        sys.exit(f"md5 {md5} không phải bản gốc 5.18.2 ({ORIG_MD5}): không vá")
    if hashlib.sha1(data[:-20]).digest() != bytes(data[-20:]):
        sys.exit("20 byte cuối không phải SHA1 của phần trước: không vá")
    if data[OFFSET : OFFSET + 4] != OLD:
        sys.exit(f"byte tại 0x{OFFSET:X} là {data[OFFSET:OFFSET + 4].hex()}, không phải {OLD.hex()}")
    data[OFFSET : OFFSET + 4] = NEW
    data[-20:] = hashlib.sha1(data[:-20]).digest()
    if hashlib.md5(data).hexdigest() != PATCHED_MD5:
        sys.exit("md5 bản vá không khớp: không ghi")
    open(dst, "wb").write(data)
    print(f"đã vá → {dst} (md5 {PATCHED_MD5})")


if __name__ == "__main__":
    main()
