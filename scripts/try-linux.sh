#!/usr/bin/env bash
# Opens each program of the suite that runs on Linux on a screen of its own and photographs it. For the workflow `linux.yml`, or a PC
# with Xvfb, xfwm4, picom, feh, xdotool and ImageMagick:
#   xvfb-run -a -s "-screen 0 1280x900x24" dbus-run-session scripts/try-linux.sh target/debug shots
# Each is seen as on a desktop that blurs what is behind a window. Some are seen again as on one that does not, and on one that blends
# nothing (`sharp-` and `plain-` in the name of the picture). Fails when one ends by itself, shows no window or an empty one.
set -u
build=$(realpath "$1"); mkdir -p "$2"; out=$(realpath "$2"); here=$(realpath "$(dirname "$0")/..")
export SUITE_LANG_DIR="$here/crates/lang/words" XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-$(mktemp -d)}"
export RUST_BACKTRACE=1
chmod 700 "$XDG_RUNTIME_DIR"
printf 'uma linha\noutra, com acentos: ação\n' > "$out/texto.txt"
convert -size 640x400 gradient:navy-orange "$out/foto.png"
convert -size 1280x900 plasma:'#1d4e89-#f2a65a' -blur 0x6 -fill white -pointsize 60 -gravity center -annotate 0 'papel de parede' "$out/wall.png"
# The dark mode of the desktop, when there is somebody to tell it.
gsettings set org.gnome.desktop.interface color-scheme prefer-dark 2>/dev/null
bad=0 scene= blender= manager=
declare -A drawn_windows=()
# desktop <name> <SUITE_BLUR> <on or off: xfwm4 blends the windows itself> [options of picom, that blends them in its place]
desktop() {
    scene=$1; export SUITE_BLUR=$2; local own=$3; shift 3
    for old in $blender $manager; do kill "$old"; wait "$old" 2>/dev/null; done
    blender=
    xfwm4 --replace --compositor="$own" >"$out/${scene}xfwm4.log" 2>&1 & manager=$!
    sleep 2
    # (each time: a screen with no program left on it forgets its wallpaper)
    feh --no-fehbg --bg-fill "$out/wall.png"
    [ $# -gt 0 ] && { picom "$@" >"$out/${scene}picom.log" 2>&1 & blender=$!; }
    sleep 2
}
# How much of a window differs from the wallpaper and how many colours it has: one that draws nothing is the wallpaper, or one colour.
empty() {
    local X=0 Y=0 WIDTH=0 HEIGHT=0 crop changed colours
    eval "$(xdotool getwindowgeometry --shell "$1" | grep -E '^(X|Y|WIDTH|HEIGHT)=[0-9-]+$')"
    # (its middle, without the frame and the shadow)
    crop="$((WIDTH * 8 / 10))x$((HEIGHT * 8 / 10))+$((X + WIDTH / 10))+$((Y + HEIGHT / 10))"
    convert "$2" -crop "$crop" +repage "$XDG_RUNTIME_DIR/a.png"; convert "$out/wall.png" -crop "$crop" +repage "$XDG_RUNTIME_DIR/b.png"
    changed=$(convert "$XDG_RUNTIME_DIR/a.png" "$XDG_RUNTIME_DIR/b.png" -compose difference -composite -colorspace gray -threshold 5% -format '%[fx:int(100*mean)]' info:)
    colours=$(identify -format '%k' "$XDG_RUNTIME_DIR/a.png")
    echo "$changed% drawn, $colours colours"
    [ "${changed:-0}" -lt 30 ] || [ "${colours:-0}" -lt 20 ]
}
open() {
    local name=$1; shift
    export SUITE_DATA_DIR; SUITE_DATA_DIR=$(mktemp -d)
    "$build/$name" "$@" >"$out/$scene$name.log" 2>&1 &
    local process=$! window=
    for _ in $(seq 60); do
        window=$(xdotool search --onlyvisible --pid "$process" 2>/dev/null | head -1)
        [ -n "$window" ] && break
        kill -0 "$process" 2>/dev/null || break
        sleep 0.5
    done
    [ -n "$window" ] && xdotool windowmove "$window" 160 90
    sleep 4
    if [ -n "$window" ] && [ -n "${keys:-}" ]; then
        xdotool windowfocus --sync "$window"; xdotool type --delay 80 "$keys"; xdotool key Return; sleep 1
    fi
    if ! import -window root "$out/$scene$name.png"; then
        echo "FAILED $scene$name: screenshot failed"; bad=1
    elif ! kill -0 "$process" 2>/dev/null; then
        wait "$process"; echo "FAILED $scene$name: it ended with $?"; tail -30 "$out/$scene$name.log"; bad=1
    elif [ -z "$window" ]; then
        echo "FAILED $scene$name: no window"; tail -30 "$out/$scene$name.log"; bad=1
    elif drawn=$(empty "$window" "$out/$scene$name.png"); then
        echo "FAILED $scene$name: an empty window, $drawn"; tail -30 "$out/$scene$name.log"; bad=1
    else
        drawn_windows["$scene$name"]=1
        echo "ok     $scene$name: $(xdotool getwindowname "$window"), $drawn"
    fi
    kill "$process" 2>/dev/null; wait "$process" 2>/dev/null
}
# (not with `glx`: with no graphics card it shows nothing of any program)
desktop '' 1 off --config /dev/null --backend xrender --no-use-damage --blur-method gaussian --blur-size 25 --blur-deviation 9
keys='12*12' open calculator
# (every other program with a window that is not of Windows alone, so that a new one enters by itself)
for name in $(sed -n 's/^\([a-z0-9]*\) |.*/\1/p' "$here/crates/apps/programs.txt"); do
    case $name in calculator | editor | viewer | agent) continue ;; esac
    grep -A2 "^name = \"$name\"" "$here/crates/apps/Cargo.toml" | grep -q required-features || open "$name"
done
open editor "$out/texto.txt"
open viewer "$out/foto.png"
# Keep separate evidence for the eight Creative programs, including missing entries in the loop.
for name in skendor cromel glifora ondel kadrel plandra tablen ignera; do
    if [ -z "${drawn_windows[$name]:-}" ] || [ ! -s "$out/$name.png" ]; then
        echo "FAILED $name: missing Creative window screenshot"
        bad=1
    fi
done
desktop sharp- '' on
for name in calculator planner; do open "$name"; done
desktop plain- '' off
for name in calculator planner; do open "$name"; done
# The server for agents has no window: it answers on its output.
ask='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"try","version":"1"}}}'
if said=$(echo "$ask" | SUITE_DATA_DIR=$(mktemp -d) timeout 20 "$build/agent" 2>"$out/agent.log") && [[ $said == *'"result"'* ]]; then
    echo "ok     agent"
else
    echo "FAILED agent: ${said:-nothing said}"; cat "$out/agent.log"; bad=1
fi
exit $bad
