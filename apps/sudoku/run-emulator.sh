#! /bin/sh
# Run Sudoku on the PC (SDL2), emulating a Kindle Oasis 3. The game in progress
# is kept in ./emulator-data.
cd "$(dirname "$0")" || exit 1
[ -e fonts ] || ln -s ../../assets/fonts fonts
cargo build --features emulator --bin sudoku-emulator || exit 1
mkdir -p emulator-data
cd emulator-data || exit 1
[ -e fonts ] || ln -s ../fonts fonts
exec ../../../target/debug/sudoku-emulator "$@"
