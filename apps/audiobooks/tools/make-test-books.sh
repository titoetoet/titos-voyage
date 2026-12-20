#! /bin/sh
# Test audiobooks for the emulator, in audiobooks-data/us (the Kindle's /mnt/us):
# an .m4b with chapters and a cover, a folder of mp3s (a chapter per file), a lone mp3.
# Needs ffmpeg. The audio is a quiet tone, the durations are short.
set -e
cd "$(dirname "$0")/.."
US=audiobooks-data/us
mkdir -p "$US/Audiobooks/Deep Work" "$US/Books" "$US/Documents" "$US/Downloads" "$US/Music"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
tone() { # seconds frequency output [extra args]
	out=$3 ; secs=$1 ; freq=$2 ; shift 3
	ffmpeg -loglevel error -y -f lavfi -i "sine=frequency=$freq:sample_rate=44100:duration=$secs" -af volume=0.15 "$@" "$out"
}

# Atomic Habits.m4b: 9 chapters, embedded cover.
cat > "$TMP/meta.txt" <<META
;FFMETADATA1
title=Atomic Habits
artist=James Clear
composer=James Clear
album=Atomic Habits
META
start=0
for ch in "Introduction:84" "The Surprising Power of Atomic Habits:96" "How Your Habits Shape Your Identity:105" \
          "The 1% Better Rule:90" "The Two-Minute Rule:126" "How to Build Better Habits:78" \
          "How to Break Bad Habits:99" "Environment Design:84" "The Role of Family and Friends:66" ; do
	title=${ch%:*} ; secs=${ch##*:}
	end=$((start + secs * 1000))
	printf '[CHAPTER]\nTIMEBASE=1/1000\nSTART=%s\nEND=%s\ntitle=%s\n' "$start" "$end" "$title" >> "$TMP/meta.txt"
	start=$end
done
ffmpeg -loglevel error -y -f lavfi -i "testsrc2=size=300x400:duration=1" -frames:v 1 -vf format=gray "$TMP/cover.png"
tone $((start / 1000)) 330 "$TMP/book.m4a" -c:a aac -b:a 32k -ac 1
ffmpeg -loglevel error -y -i "$TMP/book.m4a" -i "$TMP/meta.txt" -i "$TMP/cover.png" -map 0:a -map 2:v \
	-map_metadata 1 -map_chapters 1 -c copy -disposition:v attached_pic -f mp4 "$US/Audiobooks/Atomic Habits.m4b"

# Deep Work: one mp3 per chapter.
n=1
for title in "Introduction" "Deep Work Is Valuable" "Deep Work Is Rare" "Deep Work Is Meaningful" "Rule 1 - Work Deeply" ; do
	tone $((40 + n * 7)) 440 "$US/Audiobooks/Deep Work/0$n - $title.mp3" -c:a libmp3lame -b:a 64k -ac 1 \
		-metadata title="$title" -metadata artist="Cal Newport" -metadata album="Deep Work" -metadata track=$n
	n=$((n + 1))
done

# A lone mp3, no album tag.
tone 150 262 "$US/Audiobooks/Psychology of Money.mp3" -c:a libmp3lame -b:a 64k -ac 1 \
	-metadata title="The Psychology of Money" -metadata artist="Morgan Housel"
echo "Test books in $US/Audiobooks."
