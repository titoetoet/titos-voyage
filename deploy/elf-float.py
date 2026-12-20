"""Checks that an ARM ELF binary has the float ABI a Titos platform needs.

    python3 -I deploy/elf-float.py <binary> hard|soft

Hard-float (Oasis 3, Paperwhite 12) and soft-float (Oasis 2, Voyage) binaries can't run on each other's
firmware: titos-release.sh refuses to package the wrong one. The ABI is in e_flags
(EF_ARM_ABI_FLOAT_HARD 0x400, EF_ARM_ABI_FLOAT_SOFT 0x200).
"""
import struct
import sys

path, want = sys.argv[1], sys.argv[2]
with open(path, 'rb') as f:
    head = f.read(52)
if head[:4] != b'\x7fELF' or head[4] != 1 or struct.unpack_from('<H', head, 18)[0] != 40:
    sys.exit(f'{path}: not a 32-bit ARM ELF binary')
flags = struct.unpack_from('<I', head, 36)[0]
got = 'hard' if flags & 0x400 else 'soft'
if got != want:
    sys.exit(f'{path}: {got}-float, this platform needs {want}-float (KINDLE_TARGET?)')
