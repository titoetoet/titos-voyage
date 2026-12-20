#! /bin/sh
# How much of the Rust code is still Plato's: lines whose last change (git blame, following
# moves and copies across files, ignoring whitespace) is a commit of upstream Plato, i.e. an
# ancestor of `upstream/master` (or $PLATO_REF). Counted by commit, not author name.
#   tools/plato-share.sh [path…]     (default: every *.rs in crates/ and apps/)
set -e
cd "$(git rev-parse --show-toplevel)"
REF=${PLATO_REF:-upstream/master}
git rev-parse -q --verify "$REF^{commit}" > /dev/null || { echo "No $REF: git fetch upstream (Plato)." >&2; exit 1; }
[ $# -gt 0 ] || set -- crates apps
UP=$(mktemp)
trap 'rm -f "$UP"' EXIT
git rev-list "$REF" > "$UP"

git ls-files -- "$@" | grep '\.rs$' | while read -r f ; do
	git blame -w -M -C -C --line-porcelain -- "$f" | awk -v f="$f" -v up="$UP" '
		BEGIN { while ((getline s < up) > 0) plato[s] = 1 }
		/^[0-9a-f]{40} / { total++; if ($1 in plato) old++ }
		END { printf "%s %d %d\n", f, total, old }'
done | awk '
	{
		# Group by the first two path components (crates/document, apps/home).
		n = split($1, p, "/"); g = (n > 2) ? p[1] "/" p[2] : p[1]
		t[g] += $2; o[g] += $3; T += $2; O += $3
	}
	END {
		for (g in t) printf "%-28s %7d lines  %3.0f%% Plato\n", g, t[g], t[g] ? 100 * o[g] / t[g] : 0
		printf "%-28s %7d lines  %3.0f%% Plato\n", "TOTAL", T, T ? 100 * O / T : 0
	}' | sort
