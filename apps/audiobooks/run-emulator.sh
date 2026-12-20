#! /bin/sh
# Run Audiobooks on the PC (SDL2), emulating a Kindle Oasis 3. The library goes to
# ./audiobooks-data, the import browser starts in ./audiobooks-data/us (the Kindle's /mnt/us).
cd "$(dirname "$0")" || exit 1
[ -e fonts ] || ln -s ../../assets/fonts fonts
exec cargo run --features emulator --bin audiobooks-emulator "$@"
