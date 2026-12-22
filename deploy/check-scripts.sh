#! /bin/sh
# Every shell script in a dist/ folder must parse (apps/home/dist.sh, deploy/app-dist.sh): a syntax
# error in titos.sh would leave the Kindle without Titos, and without the loop that rolls back.
#   deploy/check-scripts.sh <folder>
set -e
[ -n "$(find "$1" -name '*.sh' | head -n 1)" ] || { echo "No scripts in $1." >&2; exit 1; }
find "$1" -name '*.sh' | while read -r f; do
	sh -n "$f" || { echo "$f doesn't parse." >&2; exit 1; }
done
