"""Checks that ARM ELF files run on a Cortex-A9 (the Kindle Voyage's i.MX6 SoloLite).

    python3 -I deploy/elf-cpu.py <file>...

The soft-float package (`oasis2`) is for the Oasis 2 (Cortex-A7) and the Voyage (Cortex-A9). The
Cortex-A9 has VFPv3 and NEON, but neither VFPv4's fused multiply-add (vfma, vfms, vfnma, vfnms,
scalar or NEON) nor the integer divide instructions (sdiv, udiv): code built for the Cortex-A7 uses
both, and dies on the Voyage with SIGILL (an "illegal instruction" at the first one it reaches,
which can be anywhere). .cargo/config.toml and deploy/build-softfloat-libs.sh build for the
Cortex-A9; titos-release.sh runs this on every binary and library of the package, so a build with
the old flags (or a dependency's own) can't be released.

Disassembles with llvm-objdump: $LLVM_OBJDUMP, else Rust's (rustup component add llvm-tools),
else the one on PATH. Without one it fails: the check is not skipped.
"""
import glob
import os
import re
import shutil
import subprocess
import sys

FORBIDDEN = re.compile(r'\s(vfma|vfms|vfnma|vfnms|sdiv|udiv)(\.\S+)?\s')


def objdump():
    if os.environ.get('LLVM_OBJDUMP'):
        return os.environ['LLVM_OBJDUMP']
    try:
        sysroot = subprocess.run(['rustc', '--print', 'sysroot'], capture_output=True, text=True, check=True).stdout.strip()
        found = glob.glob(os.path.join(sysroot, 'lib', 'rustlib', '*', 'bin', 'llvm-objdump'))
        if found:
            return found[0]
    except (OSError, subprocess.CalledProcessError):
        pass
    return shutil.which('llvm-objdump')


def main(paths):
    tool = objdump()
    if not tool:
        sys.exit('elf-cpu.py: no llvm-objdump (rustup component add llvm-tools, or LLVM_OBJDUMP=…)')
    failed = False
    for path in paths:
        out = subprocess.run([tool, '-d', '--no-show-raw-insn', path], capture_output=True, text=True)
        if out.returncode != 0:
            print(f'{path}: llvm-objdump failed: {out.stderr.strip()}', file=sys.stderr)
            failed = True
            continue
        hits = {}
        for line in out.stdout.splitlines():
            m = FORBIDDEN.search(line)
            if m:
                hits[m.group(1)] = hits.get(m.group(1), 0) + 1
        if hits:
            what = ', '.join(f'{n} × {i}' for i, n in sorted(hits.items()))
            print(f'{path}: instructions a Cortex-A9 (Kindle Voyage) does not have: {what}. '
                  'Built with the Cortex-A7 flags? (.cargo/config.toml, deploy/build-softfloat-libs.sh)', file=sys.stderr)
            failed = True
    sys.exit(1 if failed else 0)


if __name__ == '__main__':
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    main(sys.argv[1:])
