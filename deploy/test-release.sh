#! /bin/sh
# Host test of the release scripts (mise run release:test): no network, no real key, nothing
# published. A copy of the scripts in a throwaway git repository with a local "origin", and a
# fake `gh` that only writes down how it was called.
set -e
ROOT=$(cd "$(dirname "$0")/.." && pwd)
WORK=$(mktemp -d "${TMPDIR:-/tmp}/titos-release-test.XXXXXX")
trap 'rm -rf "$WORK"' EXIT
FAILED=0
# Run by hand, not by mise: its shim finds no minisign outside this repository.
M=$(cd "$ROOT" && mise which minisign 2> /dev/null) && PATH=$(dirname "$M"):$PATH
# Nothing of the caller's settings (mise.toml points at the real key and repository).
unset TITOS_RELEASE_DIRTY TITOS_RELEASE_OUT TITOS_RELEASE_DIST TITOS_RELEASE_APPS TITOS_RELEASE_CHANNEL \
	TITOS_RELEASE_NOTES TITOS_PUBLISHED_MANIFEST TITOS_PUBLISH_FIRST TITOS_SIGN_KEY TITOS_SIGN_PUB KINDLE_TARGET \
	CARGO_TARGET_DIR CARGO_BUILD_TARGET_DIR
export TITOS_RELEASE_DEST=github:example/none
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null
export GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.invalid GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.invalid

# expect NAME STATUS TEXT COMMAND…: its exit status (0, or 1 for any failure) and a piece of its output.
expect() {
	name=$1 want=$2 text=$3
	shift 3
	got=0
	"$@" > "$WORK/out" 2>&1 || got=1
	if [ $got = "$want" ] && { [ -z "$text" ] || grep -qF -- "$text" "$WORK/out"; }; then
		echo "ok   $name"
	else
		echo "FAIL $name (exit $got, want $want with \"$text\")"
		sed 's/^/     | /' "$WORK/out"
		FAILED=1
	fi
}

# ------------------------------------------------------------------ release-guard.sh

git init -q --bare -b main "$WORK/origin.git"
git clone -q "$WORK/origin.git" "$WORK/repo" 2> /dev/null
R=$WORK/repo
cd "$R"
git checkout -q -B main
mkdir deploy
cp "$ROOT"/deploy/*.sh "$ROOT"/deploy/*.py deploy/
git add . && git commit -q -m one && git push -q origin main
expect "HEAD is origin/main" 0 "" deploy/release-guard.sh
git commit -q --allow-empty -m two
expect "a commit that isn't pushed: refused" 1 "0 commits behind, 1 ahead" deploy/release-guard.sh
git push -q origin main
git reset -q --hard HEAD~1
# The remote-tracking branch is stale too: only a fetch can tell.
git update-ref refs/remotes/origin/main HEAD
expect "behind main, not fetched: refused" 1 "1 commits behind, 0 ahead" deploy/release-guard.sh
expect "behind main: titos-release.sh refuses" 1 "isn't origin/main" env KINDLE_TARGET=armv7-unknown-linux-gnueabi TITOS_SIGN_KEY="$ROOT/deploy/titos-update.pub" deploy/titos-release.sh
expect "no key: titos-release.sh refuses" 1 "no minisign secret key" deploy/titos-release.sh
expect "behind main, TITOS_RELEASE_DIRTY=1: goes on" 0 "Not for a release" env TITOS_RELEASE_DIRTY=1 deploy/release-guard.sh
git remote set-url origin "$WORK/gone.git"
expect "main can't be fetched: refused" 1 "Can't fetch origin/main" deploy/release-guard.sh
git remote set-url origin "$WORK/origin.git"
git merge -q --ff-only origin/main 2> /dev/null || git pull -q --ff-only origin main

# ------------------------------------------------------------------ titos-publish.sh

mkdir "$WORK/bin"
cat > "$WORK/bin/gh" << EOF2
#! /bin/sh
echo "gh \$*" >> "$WORK/gh.log"
EOF2
chmod +x "$WORK/bin/gh"
PATH=$WORK/bin:$PATH
O=$WORK/release
export TITOS_RELEASE_OUT=$O
release() { # BUILD: a finished release of it in $O
	rm -rf "$O"
	mkdir "$O"
	p=oasis2
	echo "$p" > "$O/titos-0.1.0-b$1-$p.tar.gz"
	echo sig > "$O/titos-0.1.0-b$1-$p.tar.gz.minisig"
	echo "{\"trial\": false, \"commit\": \"${2:-0123456789abcdef0123456789abcdef01234567}\"}" > "$O/titos-0.1.0-b$1-$p.json"
	echo "{\"build\": $1, \"packages\": {\"oasis2\": {}}}" > "$O/latest.json"
}
published() { echo "{\"version\": \"0.1.0\", \"build\": $1}" > "$WORK/published.json"; }
export TITOS_PUBLISHED_MANIFEST=$WORK/published.json
no_gh() {
	if [ -e "$WORK/gh.log" ]; then echo "FAIL $1: gh was called"; cat "$WORK/gh.log"; FAILED=1; rm -f "$WORK/gh.log"; fi
}

published 1663
release 1592
expect "lower build than the published: refused" 1 "Build 1592 isn't higher than the published build 1663" deploy/titos-publish.sh
release 1663
expect "same build: refused" 1 "isn't higher" deploy/titos-publish.sh
release 1664
echo '<html>not found</html>' > "$WORK/published.json"
expect "published manifest isn't one: refused" 1 "No build number in the published manifest" deploy/titos-publish.sh
echo '{"build": "9999"}' > "$WORK/published.json"
expect "published build isn't a number: refused" 1 "No build number in the published manifest" deploy/titos-publish.sh
rm "$WORK/published.json"
expect "published manifest can't be read: refused" 1 "Can't read the published manifest" deploy/titos-publish.sh
expect "published manifest can't be read (URL): refused" 1 "Can't read the published manifest" \
	env TITOS_PUBLISHED_MANIFEST="file://$WORK/none.json" deploy/titos-publish.sh
published 1663
sed -i 's/1664/1665/' "$O/latest.json"
expect "manifest of another build than the packages: refused" 1 "isn't build 1665" deploy/titos-publish.sh
no_gh "refused releases"

release 1664
expect "higher build: published" 0 "Published v0.1.0-b1664" deploy/titos-publish.sh
expect "… the packages in a draft first, latest last" 0 "" sh -c '
	[ "$(sed "s/ --.*//" "$1")" = "gh release create v0.1.0-b1664
gh release upload v0.1.0-b1664
gh release edit v0.1.0-b1664" ] && sed -n 3p "$1" | grep -q -- "--draft=false --latest"' - "$WORK/gh.log"
expect "… the tag on the commit that was built" 0 "--target 0123456789abcdef0123456789abcdef01234567 --draft" sed -n 1p "$WORK/gh.log"
rm -f "$WORK/gh.log"
expect "higher build, manifest by URL: published" 0 "Published v0.1.0-b1664" \
	env TITOS_PUBLISHED_MANIFEST="file://$WORK/published.json" deploy/titos-publish.sh
rm -f "$WORK/gh.log" "$WORK/published.json"
expect "TITOS_PUBLISH_FIRST=1: nothing to compare with" 0 "Published v0.1.0-b1664" env TITOS_PUBLISH_FIRST=1 deploy/titos-publish.sh
rm -f "$WORK/gh.log"

release 1664 main
expect "packages that don't say their commit: refused" 1 "don't say which commit" env TITOS_PUBLISH_FIRST=1 deploy/titos-publish.sh
release 1664
echo '{"build": 1664, "packages": {"oasis2": {}, "oasis3": {}}}' > "$O/latest.json"
expect "a manifest with another Kindle's package: refused" 1 "other packages than the Voyage's" env TITOS_PUBLISH_FIRST=1 deploy/titos-publish.sh
release 1664
for x in tar.gz tar.gz.minisig json; do cp "$O/titos-0.1.0-b1664-oasis2.$x" "$O/titos-0.1.0-b1664-oasis3.$x"; done
expect "another Kindle's package: refused" 1 "isn't the Voyage's package" env TITOS_PUBLISH_FIRST=1 deploy/titos-publish.sh
no_gh "packages without one commit"
release 1664

if command -v rsync > /dev/null; then
	unset TITOS_PUBLISHED_MANIFEST
	mkdir "$WORK/www"
	export TITOS_RELEASE_DEST="$WORK/www/"
	expect "rsync, nothing there yet: refused" 1 "TITOS_PUBLISH_FIRST=1" deploy/titos-publish.sh
	expect "rsync, the first release" 0 "Published" env TITOS_PUBLISH_FIRST=1 deploy/titos-publish.sh
	expect "rsync, the same build again: refused" 1 "isn't higher than the published build 1664" deploy/titos-publish.sh
	release 1670
	expect "rsync, a higher build" 0 "Published: build 1664" deploy/titos-publish.sh
	export TITOS_RELEASE_DEST=github:example/none TITOS_PUBLISHED_MANIFEST="$WORK/published.json"
fi

# ------------------------------------------------------------------ titos-package.sh, titos-sign.sh

# As much of the tree as they read: one app, and dist/ folders whose binaries are an ELF header.
mkdir -p system/applications apps/notes/contrib apps/multicall/src
mkdir -p apps/home
cp "$ROOT/apps/home/dist.sh" "$ROOT/apps/home/build.sh" apps/home/
cp "$ROOT/system/kpm-app.sh" system/
cp "$ROOT/system/applications/notes.sh" system/applications/
cp "$ROOT/apps/notes/contrib/app.conf" "$ROOT/apps/notes/contrib/titos-app.sh" apps/notes/contrib/
echo '    ("notes", notes_main::main),' > apps/multicall/src/main.rs
printf 'dist/\n' > .gitignore
git add . && git commit -q -m tree && git push -q origin main
dist() { # BUILD hard|soft [GIT]
	rm -rf apps/home/dist apps/notes/dist
	mkdir -p apps/home/dist/scripts apps/home/dist/apps apps/home/dist/libs apps/notes/dist/libs
	python3 -I - "$2" apps/home/dist/titos apps/notes/dist/notes <<'EOF'
import os, struct, sys
flags = 0x05000400 if sys.argv[1] == "hard" else 0x05000200
for path in sys.argv[2:]:
    head = bytearray(b"\x7fELF\x01\x01\x01".ljust(52, b"\0"))
    struct.pack_into("<HH", head, 16, 2, 40)
    struct.pack_into("<I", head, 36, flags)
    open(path, "wb").write(bytes(head) + path.encode())
    os.chmod(path, 0o755)
EOF
	echo lib > apps/home/dist/libs/libz.so.1
	echo lib > apps/notes/dist/libs/libz.so.1
	echo mine > apps/home/dist/titos.toml
	echo "0.1.0 $1 ${3:-$(git rev-parse --short HEAD)}" > apps/home/dist/VERSION
	touch -d '1 minute ago' apps/home/dist/VERSION
}
json() { python3 -I -c 'import json,sys; m=json.load(open(sys.argv[1])); print(eval(sys.argv[2]))' "$1" "$2"; }

minisign -G -W -p "$WORK/test.pub" -s "$WORK/test.key" > /dev/null
minisign -G -W -p "$WORK/other.pub" -s "$WORK/other.key" > /dev/null
export TITOS_SIGN_PUB=$WORK/test.pub TITOS_RELEASE_NOTES="Một dòng \"cho\" người dùng"
A=titos-0.1.0-b1700-oasis3 B=titos-0.1.0-b1700-oasis2
rm -rf "$O"

dist 1700 soft
expect "soft-float binaries in the hard-float package: refused" 1 "soft-float" deploy/titos-package.sh
dist 1700 hard 0badc0de
expect "dist/ of another commit: refused" 1 "not from HEAD" deploy/titos-package.sh
dist 1700 hard "$(git rev-parse --short HEAD)-dirty"
expect "dist/ with uncommitted changes: refused" 1 "uncommitted changes" deploy/titos-package.sh
dist 1700 hard
# The binaries come from <repo>/target (deploy/target.sh): a build that goes elsewhere, or a
# target/ shared with another checkout, is refused before anything is built or packaged.
for s in deploy/titos-package.sh apps/home/dist.sh apps/home/build.sh "deploy/app-dist.sh notes"; do
	# shellcheck disable=SC2086 # the script and its argument
	expect "CARGO_TARGET_DIR set: ${s#*/} refuses" 1 "CARGO_TARGET_DIR is set ($WORK/elsewhere)" env CARGO_TARGET_DIR="$WORK/elsewhere" $s
	# shellcheck disable=SC2086
	expect "CARGO_BUILD_TARGET_DIR set: ${s#*/} refuses" 1 "CARGO_TARGET_DIR is set" env CARGO_BUILD_TARGET_DIR="$WORK/elsewhere" $s
done
# A cargo config can redirect the build as well: cargo is told where, every time.
printf '#! /bin/sh\necho "cargo $*" >> "%s"\n' "$WORK/cargo.log" > "$WORK/bin/cargo"
chmod +x "$WORK/bin/cargo"
mkdir -p libs && touch libs/libharfbuzz.so
expect "build.sh builds" 0 "" apps/home/build.sh
expect "app-dist.sh --build builds" 0 "" deploy/app-dist.sh --build notes
expect "… every cargo call into this checkout's target/" 0 "3 3" sh -c \
	'echo "$(wc -l < "$1") $(grep -c -- "^cargo zigbuild --target-dir $2/target " "$1")"' - "$WORK/cargo.log" "$R"
rm -rf "$WORK/bin/cargo" "$WORK/cargo.log" libs
mkdir "$WORK/elsewhere"
ln -s "$WORK/elsewhere" target
for s in deploy/titos-package.sh apps/home/dist.sh apps/home/build.sh "deploy/app-dist.sh notes"; do
	# shellcheck disable=SC2086
	expect "target/ is a link: ${s#*/} refuses" 1 "target is a link (to $WORK/elsewhere)" $s
done
expect "… nothing built into it, nothing packaged" 0 "" sh -c '[ -z "$(ls -A "$1")" ] && ! [ -e "$2" ]' - "$WORK/elsewhere" "$O"
rm target
expect "package, without a key" 0 "Packaged Titos 0.1.0 build 1700" deploy/titos-package.sh
expect "… not signed, no manifest" 0 "" sh -c '[ -f "$1.tar.gz" ] && [ -f "$1.json" ] && ! [ -e "$1.tar.gz.minisig" ] && ! [ -e "${1%/*}/latest.json" ]' - "$O/$A"
expect "… not published either" 1 "isn't the Voyage's package" deploy/titos-publish.sh
expect "… Titos and the app in it, not the Kindle's settings" 0 "titos/apps/notes.sh" sh -c '
	tar -tzf "$1" | tee "$1.list"; grep -qx notes/notes "$1.list" && ! grep -q titos.toml "$1.list"; s=$?; rm "$1.list"; exit $s' - "$O/$A.tar.gz"
expect "sign without a key: refused" 1 "TITOS_SIGN_KEY" deploy/titos-sign.sh
expect "sign with a key Titos doesn't know: refused" 1 "its signature isn't one for" env TITOS_SIGN_KEY="$WORK/other.key" deploy/titos-sign.sh
expect "… no manifest, no signature left" 1 "" sh -c 'ls "$1" | grep -e latest.json -e minisig' - "$O"
# One from before this check was there, or copied in by hand.
minisign -S -s "$WORK/other.key" -m "$O/$A.tar.gz" -t "titos oasis3 1700 0.1.0" > /dev/null
cp "$O/$A.tar.gz.minisig" "$WORK/bad.minisig"
export TITOS_SIGN_KEY=$WORK/test.key
expect "sign, over a signature of another key" 0 "Signed Titos 0.1.0 build 1700" deploy/titos-sign.sh
expect "… replaced" 1 "" cmp "$WORK/bad.minisig" "$O/$A.tar.gz.minisig"
expect "… the signature says platform, build, version" 0 "titos oasis3 1700 0.1.0" minisign -V -Q -p "$WORK/test.pub" -m "$O/$A.tar.gz"
expect "… the manifest" 0 "['build', 'min_build', 'notes', 'packages', 'version'] 1700 ['oasis3'] $A.tar.gz $A.tar.gz.minisig" \
	json "$O/latest.json" '" ".join(map(str, [sorted(m), m["build"], list(m["packages"]), m["packages"]["oasis3"]["url"], m["packages"]["oasis3"]["minisig"]]))'
expect "… the notes as given" 0 "$TITOS_RELEASE_NOTES" json "$O/latest.json" 'm["notes"]'
expect "… the package's size and sha256" 0 "$(stat -c %s "$O/$A.tar.gz") $(sha256sum "$O/$A.tar.gz" | cut -d ' ' -f 1)" \
	json "$O/latest.json" '"%d %s" % (m["packages"]["oasis3"]["size"], m["packages"]["oasis3"]["sha256"])'
cp "$O/$A.tar.gz.minisig" "$WORK/first.minisig"

dist 1700 soft
# The made-up binaries can't be disassembled: a fake objdump (deploy/elf-cpu.py), with an
# instruction the Voyage's Cortex-A9 doesn't have when $WORK/fma is there.
cat > "$WORK/bin/objdump" << EOF2
#! /bin/sh
if [ -e "$WORK/fma" ]; then echo "  100:  vfma.f32 s0, s1, s2"; fi
EOF2
chmod +x "$WORK/bin/objdump"
export LLVM_OBJDUMP=$WORK/bin/objdump
: > "$WORK/fma"
expect "soft-float, instructions the Voyage doesn't have: refused" 1 "a Cortex-A9 (Kindle Voyage) does not have" \
	env KINDLE_TARGET=armv7-unknown-linux-gnueabi deploy/titos-package.sh
rm "$WORK/fma"
expect "titos-release.sh for another Kindle: refused" 1 "for the Voyage only" env KINDLE_TARGET=arm-unknown-linux-gnueabihf deploy/titos-release.sh
expect "both platforms, same build (titos-sign.sh)" 0 "for: oasis2 oasis3" sh -c 'KINDLE_TARGET=armv7-unknown-linux-gnueabi deploy/titos-package.sh && deploy/titos-sign.sh'
expect "… the first one's signature stays" 0 "" cmp "$WORK/first.minisig" "$O/$A.tar.gz.minisig"
expect "… not published: the Voyage's alone is" 1 "isn't the Voyage's package" deploy/titos-publish.sh
# From here on, the Voyage's.
export KINDLE_TARGET=armv7-unknown-linux-gnueabi
mkdir "$WORK/other"
mv "$O/$A.tar.gz" "$O/$A.tar.gz.minisig" "$O/$A.json" "$WORK/other/"
expect "the Voyage's package alone (titos-release.sh)" 0 "for: oasis2" deploy/titos-release.sh
expect "… alone in the manifest" 0 "['oasis2']" json "$O/latest.json" 'list(m["packages"])'
published 1699
expect "… published" 0 "Published v0.1.0-b1700" deploy/titos-publish.sh
expect "… tagged where it was built" 0 "--target $(git rev-parse HEAD) --draft" cat "$WORK/gh.log"
expect "… the package, signed" 0 "$B.tar.gz $O/$B.tar.gz.minisig" cat "$WORK/gh.log"
rm -f "$WORK/gh.log"

# As in CI: packaged, handed over, then signed.
rm "$O"/*.minisig
expect "the Voyage's package, not signed: not published" 1 "Missing the signature" deploy/titos-publish.sh
printf x >> "$O/$B.tar.gz"
expect "a package changed since it was made: refused" 1 "isn't the file that was packaged" deploy/titos-sign.sh
expect "… nothing signed" 1 "" test -e "$O/$B.tar.gz.minisig"

git commit -q --allow-empty -m next && git push -q origin main
dist 1701 soft
expect "the next build" 0 "Signed Titos 0.1.0 build 1701" deploy/titos-release.sh
expect "… nothing left of the last one" 1 "" sh -c 'ls "$1" | grep b1700' - "$O"
git commit -q --allow-empty -m unpushed
dist 1702 soft
expect "trial build" 0 "Signed" env TITOS_RELEASE_DIRTY=1 deploy/titos-release.sh
expect "… not for GitHub" 1 "trial package" deploy/titos-publish.sh
no_gh "refused packages"

# ------------------------------------------------------------------ fetch.sh

echo good > "$WORK/up.txt"
GOOD=$(sha256sum < "$WORK/up.txt" | cut -d ' ' -f 1)
F=$WORK/got.txt
is() { [ "$(cat "$F" 2> /dev/null)" = "$1" ] && ! [ -e "$F.part" ]; }
expect "download with the right sha256" 0 "Downloading" deploy/fetch.sh "file://$WORK/up.txt" "$F" "$GOOD"
expect "… is there" 0 "" is good
expect "there already: checked, not downloaded" 0 "" deploy/fetch.sh "file://$WORK/none" "$F" "$GOOD"
echo poisoned > "$F"
expect "another file in the cache: downloaded again" 0 "isn't the one expected" deploy/fetch.sh "file://$WORK/up.txt" "$F" "$GOOD"
expect "… is the right one" 0 "" is good
echo evil > "$WORK/up.txt"
rm "$F"
expect "download with another sha256: refused" 1 "Not used" deploy/fetch.sh "file://$WORK/up.txt" "$F" "$GOOD"
expect "… nothing left of it" 0 "" is ""
expect "download that fails: refused" 1 "Can't download" deploy/fetch.sh "file://$WORK/none" "$F" "$GOOD"
echo poisoned > "$F"
expect "another file in the cache, and the download fails: refused" 1 "Can't download" deploy/fetch.sh "file://$WORK/none" "$F" "$GOOD"
expect "… the other file is gone" 1 "" test -e "$F"
echo poisoned > "$F"
expect "another file in the cache, and the download is wrong too: refused" 1 "Not used" deploy/fetch.sh "file://$WORK/up.txt" "$F" "$GOOD"
expect "… nothing left" 0 "" is ""

# ------------------------------------------------------------------ titos-start.sh (with a fake Kindle)

mkdir "$WORK/kindle"
cat > "$WORK/bin/pidof" << EOF
#! /bin/sh
[ -e "$WORK/kindle/running" ]
EOF
chmod +x "$WORK/bin/pidof"
# As titos.sh: leaves when another loop has the lock.
cat > "$WORK/kindle/titos.sh" << EOF
echo start >> "$WORK/kindle/starts"
[ -d "$WORK/kindle/lock" ] || [ -e "$WORK/kindle/broken" ] || touch "$WORK/kindle/running"
EOF
export TITOS_LOOP_LOCK=$WORK/kindle/lock TITOS_START_WAIT=4
start() { deploy/titos-start.sh "$WORK/kindle"; }
starts() { cat "$WORK/kindle/starts" 2> /dev/null | wc -l; }
chmod 755 deploy/titos-start.sh
expect "Titos stopped by a deploy: started" 0 "Started Titos" start
expect "Titos running: left alone" 0 "Titos is running" start
expect "… started once" 0 "1" starts
rm "$WORK/kindle/running" "$WORK/kindle/starts"
mkdir "$WORK/kindle/lock"
(sleep 2; rm -r "$WORK/kindle/lock") &
expect "the old titos.sh still ending: waited for, then started" 0 "Started Titos" start
rm "$WORK/kindle/running" "$WORK/kindle/starts"
mkdir "$WORK/kindle/lock"
sh -c 'sleep 30; :' titos.sh &
echo $! > "$WORK/kindle/lock/pid"
expect "an app open from Titos: not started over it" 0 "an app is open" start
expect "… not started" 0 "0" starts
kill $!
rm -r "$WORK/kindle/lock"
touch "$WORK/kindle/broken"
expect "Titos that doesn't start: said" 0 "WARNING: Titos didn't start" start

# ------------------------------------------------------------------ titos-deploy.sh (ssh faked)

# ssh and scp write down what they were asked; ssh fails where $WORK/ssh-fail names a word of it.
cat > "$WORK/bin/ssh" << EOF
#! /bin/sh
cat > /dev/null
echo "ssh \$*" >> "$WORK/ssh.log"
for w in \$(cat "$WORK/ssh-fail" 2> /dev/null); do
	case "\$*" in *\$w*) exit 7 ;; esac
done
exit 0
EOF
printf '#! /bin/sh\necho "scp $*" >> "%s"\n' "$WORK/ssh.log" > "$WORK/bin/scp"
chmod +x "$WORK/bin/ssh" "$WORK/bin/scp"
export KINDLE_HOST=kindle.invalid KINDLE_APP_DIR=/var/local/titos
dist 1702 soft
steps() { sed -n 's/^ssh kindle.invalid sh \([^ ]*\).*/\1/p' "$WORK/ssh.log" | sed 's|.*/||' | tr '\n' ' '; rm -f "$WORK/ssh.log"; }
expect "deploy" 0 "" deploy/titos-deploy.sh
expect "… install, post-update, start" 0 "kindle-install.sh post-update.sh -s " steps
echo kindle-install > "$WORK/ssh-fail"
expect "the install fails: its status" 1 "failed at the install, status 7" deploy/titos-deploy.sh
expect "… Titos started again, nothing else" 0 "kindle-install.sh -s " steps
echo post-update > "$WORK/ssh-fail"
expect "post-update.sh fails: its status" 1 "failed at post-update.sh" deploy/titos-deploy.sh
expect "… Titos started again, then the links" 0 "kindle-install.sh post-update.sh -s -s " steps
echo "kindle-install -s" > "$WORK/ssh-fail"
expect "the Kindle gone after the install began: said how to start Titos" 1 "setsid sh /var/local/titos/titos.sh" deploy/titos-deploy.sh
rm -f "$WORK/ssh-fail" "$WORK/ssh.log"

# ------------------------------------------------------------------ check-scripts.sh

mkdir -p "$WORK/dist/scripts"
expect "a dist/ without scripts: refused" 1 "No scripts" deploy/check-scripts.sh "$WORK/dist"
echo 'echo ok' > "$WORK/dist/titos.sh"
echo 'echo ok' > "$WORK/dist/scripts/z last.sh"
expect "scripts that parse" 0 "" deploy/check-scripts.sh "$WORK/dist"
echo 'if true; then echo' > "$WORK/dist/scripts/broken.sh"
expect "one that doesn't, not the last: refused" 1 "broken.sh doesn't parse" deploy/check-scripts.sh "$WORK/dist"

[ $FAILED = 0 ] && echo "All passed."
exit $FAILED
