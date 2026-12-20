#!/bin/sh
# build-dropbear-koa2.sh – Jobman's dropbear for the Kindle Oasis 2 (FW 5.16.2.1.1, soft-float).
#
# Jobman (KindleTweaks), which gives the Oasis 3 its SSH, doesn't support firmware below 5.16.3,
# and the KOA2's own /etc/upstart/sshd.conf points at a /usr/local/sbin/dropbear the production
# image doesn't ship. So the same dropbear Jobman builds (its pinned dropbear commit + its
# dropbear.patch: host keys and authorized_keys under /mnt/us/jobman/ssh/etc/dropbear, -H, -Y)
# is built here, static against musl, soft-float ABI, so it runs whatever the libc. Tito's
# system/scripts/usb-ssh.sh then finds it where it looks on the Oasis 3:
# /mnt/us/jobman/bin/dropbearmulti.
#
# Also OpenSSH's sftp-server, as Jobman does (its dropbear runs /mnt/us/jobman/bin/sftp-server):
# the computer's scp speaks SFTP (OpenSSH ≥ 9), which the deploy tasks need.
#
#   deploy/build-dropbear-koa2.sh        (mise run koa2:dropbear)
#                                        → thirdparty/koa2-ssh/{dropbearmulti,sftp-server}
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
JOBMAN_COMMIT=${JOBMAN_COMMIT:-a64e5820bf0fc8d2243ca321502e719b20859d79}   # Jobman 1.3.1
DROPBEAR_COMMIT=${DROPBEAR_COMMIT:-90c18ccd1fa922d199934067d6cd0f87756f4c11} # its submodule
OPENSSH_VERSION=${OPENSSH_VERSION:-9.9p2}
SRC="$ROOT/thirdparty/koa2-ssh"
OUT="$SRC/dropbearmulti"
# Cortex-A9 baseline (VFPv3, no integer divide): runs on the Oasis 2 and the Voyage alike.
CC="zig cc -target arm-linux-musleabi -mcpu=cortex_a9 -mfloat-abi=softfp -mfpu=neon"

mkdir -p "$SRC"
cd "$SRC"

fetch() { # url file
	[ -e "$2" ] || { echo "Downloading $1"; curl -fsSL --retry 3 -o "$2.part" "$1" && mv "$2.part" "$2"; }
}
fetch "https://raw.githubusercontent.com/KindleTweaks/Jobman/$JOBMAN_COMMIT/companion/dropbear.patch" dropbear.patch
fetch "https://github.com/mkj/dropbear/archive/$DROPBEAR_COMMIT.tar.gz" "dropbear-$DROPBEAR_COMMIT.tar.gz"

DB="$SRC/dropbear-$DROPBEAR_COMMIT"
rm -rf "$DB"
tar xzf "dropbear-$DROPBEAR_COMMIT.tar.gz"
(cd "$DB/src" && patch -p1 -l < "$SRC/dropbear.patch")

cd "$DB"
# Jobman's configure line, with zig's musl in place of the kindlehf toolchain.
./configure --host=arm-linux-musleabi \
	--disable-syslog --disable-pam --disable-shadow --disable-zlib \
	--disable-lastlog --disable-utmp --disable-utmpx --disable-wtmp --disable-wtmpx \
	CC="$CC" AR="zig ar" RANLIB="zig ranlib" \
	CFLAGS="-Os -DFAKE_ROOT -Wno-deprecated" LDFLAGS="-static" > "$SRC/configure.log" 2>&1 \
	|| { tail -n 30 "$SRC/configure.log"; exit 1; }
make -j"$(nproc)" PROGRAMS="dropbear dbclient scp dropbearkey" MULTI=1 STATIC=1 \
	CC="$CC" > "$SRC/make.log" 2>&1 || { tail -n 40 "$SRC/make.log"; exit 1; }
llvm-strip dropbearmulti 2> /dev/null || zig objcopy --strip-all dropbearmulti dropbearmulti.s && \
	{ [ -e dropbearmulti.s ] && mv dropbearmulti.s dropbearmulti || true; }
cp dropbearmulti "$OUT"

# --- sftp-server ----------------------------------------------------------------
fetch "https://cdn.openbsd.org/pub/OpenBSD/OpenSSH/portable/openssh-$OPENSSH_VERSION.tar.gz" "$SRC/openssh-$OPENSSH_VERSION.tar.gz"
OS="$SRC/openssh-$OPENSSH_VERSION"
rm -rf "$OS"
tar xzf "$SRC/openssh-$OPENSSH_VERSION.tar.gz" -C "$SRC"
cd "$OS"
./configure --host=arm-linux-musleabi --without-openssl --without-zlib --without-pam \
	CC="$CC" AR="zig ar" RANLIB="zig ranlib" CFLAGS="-Os" LDFLAGS="-static" \
	> "$SRC/openssh-configure.log" 2>&1 || { tail -n 30 "$SRC/openssh-configure.log"; exit 1; }
# Jobman drops this flag too (its toolchain's gcc doesn't know it; neither does clang everywhere).
sed -i 's/-fzero-call-used-regs=used//g' Makefile openbsd-compat/Makefile
make -j"$(nproc)" sftp-server > "$SRC/openssh-make.log" 2>&1 || { tail -n 40 "$SRC/openssh-make.log"; exit 1; }
zig objcopy --strip-all sftp-server "$SRC/sftp-server"

file "$OUT" "$SRC/sftp-server"
ls -l "$OUT" "$SRC/sftp-server"
