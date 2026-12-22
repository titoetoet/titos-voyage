#! /bin/sh
# Sign the packages in target/titos-release/ (deploy/titos-package.sh) and write the manifest the
# Kindle reads, latest.json (docs/titos/UPDATE.md §3). Runs nothing that was built, or downloaded
# for the build: only minisign, python3 and tar, so the key never sits beside that code (the
# `publish` job of .github/workflows/release.yml). `mise run titos:publish` uploads the result.
#
#   TITOS_SIGN_KEY        the minisign secret key (outside the repo); asks for its password
#   TITOS_SIGN_PUB        its public key (default deploy/titos-update.pub, the one inside Titos)
#   TITOS_RELEASE_NOTES   one line for people, shown on the Kindle
#   TITOS_RELEASE_CHANNEL stable (latest.json, default) or beta (beta.json)
#   TITOS_RELEASE_OUT     another release folder than target/titos-release/
set -e
ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=${TITOS_RELEASE_OUT:-$ROOT/target/titos-release}
PUB=${TITOS_SIGN_PUB:-$ROOT/deploy/titos-update.pub}

[ -n "$TITOS_SIGN_KEY" ] || { echo "TITOS_SIGN_KEY: the minisign secret key (minisign -G -s …)." >&2; exit 1; }
[ -f "$TITOS_SIGN_KEY" ] || { echo "No key at $TITOS_SIGN_KEY." >&2; exit 1; }
case $TITOS_RELEASE_CHANNEL in
	"" | stable) MANIFEST=latest.json ;;
	beta) MANIFEST=beta.json ;;
	*) echo "TITOS_RELEASE_CHANNEL: stable or beta." >&2; exit 1 ;;
esac
rm -f "$OUT/latest.json" "$OUT/beta.json"

# The packages are what their .json says, all of one build: "VERSION BUILD GIT PLATFORM…". The
# values are checked: they go on command lines below.
INFO=$(python3 -I - "$OUT" <<'EOF'
import glob, hashlib, json, os, re, sys
out = sys.argv[1]
releases, platforms = set(), []
for path in sorted(glob.glob(os.path.join(glob.escape(out), "titos-*.json"))):
    i = json.load(open(path))
    if not (re.fullmatch(r"[0-9]+(\.[0-9]+)*", i["version"]) and type(i["build"]) is int and i["build"] > 0
            and re.fullmatch(r"[0-9a-f]+(-dirty)?", i["git"]) and re.fullmatch(r"[a-z0-9]+", i["platform"])):
        sys.exit("%s: not a package's description" % path)
    name = "titos-%s-b%d-%s" % (i["version"], i["build"], i["platform"])
    if os.path.basename(path) != name + ".json":
        sys.exit("%s describes %s" % (path, name))
    data = open(path[:-len(".json")] + ".tar.gz", "rb").read()
    if (len(data), hashlib.sha256(data).hexdigest()) != (i["size"], i["sha256"]):
        sys.exit("%s.tar.gz isn't the file that was packaged" % name)
    releases.add("%s %d %s" % (i["version"], i["build"], i["git"]))
    platforms.append(i["platform"])
if not releases:
    sys.exit("No package in %s: mise run titos:package." % out)
if len(releases) > 1:
    sys.exit("Packages of several builds in %s: %s" % (out, ", ".join(sorted(releases))))
print(releases.pop(), *platforms)
EOF
)
# shellcheck disable=SC2086 # split into its words, checked above
set -- $INFO
VERSION=$1 BUILD=$2 GIT=$3
shift 3

# titos-publish.sh uploads every titos-*.tar.gz there is.
for p in "$OUT"/titos-*.tar.gz; do
	[ -f "${p%.tar.gz}.json" ] || { echo "$p: not made by titos-package.sh." >&2; exit 1; }
done
for PLATFORM in "$@"; do
	NAME=titos-$VERSION-b$BUILD-$PLATFORM.tar.gz
	[ "$(tar -xzOf "$OUT/$NAME" titos/VERSION)" = "$VERSION $BUILD $GIT" ] ||
		{ echo "$NAME: the Titos inside is another version." >&2; exit 1; }
	# The trusted comment is signed too: the Kindle installs only this platform, and only a build
	# newer than its own (no going back to an older release signed with the same key).
	COMMENT="titos $PLATFORM $BUILD $VERSION"
	SIG=$OUT/$NAME.minisig
	# As the Kindle will: signed with another key than the one inside Titos, no Kindle takes it.
	good() { [ "$(minisign -V -Q -p "$PUB" -m "$OUT/$NAME" -x "$1" 2> /dev/null)" = "$COMMENT" ]; }
	# Signed already, the other platform's package, released before this one: kept if it's good.
	# One left by a run that went wrong would otherwise be in the way until removed by hand.
	if [ -f "$SIG" ] && ! good "$SIG"; then
		echo "$NAME: the signature that was there isn't one for $PUB: signing again." >&2
		rm -f "$SIG"
	fi
	if ! [ -f "$SIG" ]; then
		# Under another name until it's checked: titos-publish.sh takes any .minisig there is.
		rm -f "$SIG.new"
		minisign -S -s "$TITOS_SIGN_KEY" -m "$OUT/$NAME" -x "$SIG.new" -t "$COMMENT" -c "Titos $VERSION build $BUILD ($GIT)"
		good "$SIG.new" || { rm -f "$SIG.new"; echo "$NAME: its signature isn't one for $PUB." >&2; exit 1; }
		mv "$SIG.new" "$SIG"
	fi
done

python3 -I - "$OUT" "$MANIFEST" "$VERSION" "$BUILD" "$TITOS_RELEASE_NOTES" "$@" <<'EOF'
import json, os, sys
out, manifest, version, build, notes, *platforms = sys.argv[1:]
packages = {}
for platform in sorted(platforms):
    name = "titos-%s-b%s-%s" % (version, build, platform)
    info = json.load(open(os.path.join(out, name + ".json")))
    packages[platform] = {"url": name + ".tar.gz", "size": info["size"], "sha256": info["sha256"],
                          "minisig": name + ".tar.gz.minisig", "unpacked": int(info["unpacked"])}
with open(os.path.join(out, manifest), "w") as f:
    json.dump({"version": version, "build": int(build), "notes": notes, "min_build": 0, "packages": packages},
              f, indent=2, ensure_ascii=False)
    f.write("\n")
EOF
echo "Signed Titos $VERSION build $BUILD ($GIT) for: $*"
ls -l "$OUT"
