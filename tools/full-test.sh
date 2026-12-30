#!/bin/sh
# The full test: the whole app with its windows beside the screen; nothing of this PC is changed.
# usage: tools/full-test.sh OUT [part...]
cd "$(dirname "$0")/.." || exit 1
out=$1; shift; mkdir -p "$out"; export SHOTS="$out"
cargo test --release --locked -j 6 --color never --features offscreen --no-run --target-dir target/offscreen > "$out/build.txt" 2>&1 || { grep -E '^(error|warning)' -A9 "$out/build.txt"; exit 1; }
grep -E '^warning' -A5 "$out/build.txt"
exe=$(ls -t target/offscreen/release/build/maclarp/*/out/maclarp-*.exe target/offscreen/release/deps/maclarp-*.exe 2>/dev/null | head -1)
one() { "$exe" "everything::$1" --ignored --nocapture > "$out/$1.txt" 2>&1; }
group() { for p in "$@"; do one "$p" & done; wait; }
if [ $# -gt 0 ]; then group "$@"; set -- "$@"; else
  # Times are only right when little else is going on.
  group times_and_triggers every_control_of_the_settings
  group dock_looks glass_looks bar_looks panel_looks
  group other_monitors other_scales memory
  group closed_menu_and_control closed_notes closed_search closed_windows
  group shortcuts keyboard screenshots own_menus own_settings updates careless_in_the_settings careless_on_the_desktop
  group small_displays middle_displays large_displays
fi
grep -hE 'BAD|panicked|checks,' "$out"/*.txt
