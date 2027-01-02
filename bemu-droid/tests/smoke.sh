#!/usr/bin/env bash
# The app on an Android emulator (the CI's android-smoke job): installed, given a disc as "Open
# with" would, started by itself; screenshots in portrait and landscape, the log, no crash.
#
#   bemu-droid/tests/smoke.sh APK DISC OUT_DIR
#
# Needs adb and a booted emulator (or phone). The APK must be debuggable (the debug one): the disc
# is put in the app's own files, which a shell cannot read for another app on recent Androids.
set -euo pipefail

apk="$1"
disc="$2"
out="$3"
package=org.bemu.droid
mkdir -p "$out"

adb wait-for-device
adb install -r -g "$apk"
adb logcat -c
# Android's own "Viewing full screen, Got it", shown over the first full screen app, takes the focus
# and the Back key
adb shell settings put secure immersive_mode_confirmations confirmed

# the disc in the app's files, opened as a file manager's "Open with" would
name=$(basename "$disc")
adb push "$disc" "/data/local/tmp/$name"
adb shell run-as "$package" mkdir -p files
adb shell run-as "$package" cp "/data/local/tmp/$name" "files/$name"
adb shell am start -W -n "$package/.MainActivity" -a android.intent.action.VIEW \
    -d "file:///data/data/$package/files/$name" -t application/octet-stream

alive() { adb shell pidof "$package" >/dev/null; }

# loaded, its autorun typed, the program started
for _ in $(seq 1 60); do
    adb logcat -d -s bemu:I | grep -q "load $name:" && break
    sleep 1
done
sleep 20
alive || { echo "the app is not running"; adb logcat -d > "$out/logcat.txt"; exit 1; }
adb exec-out screencap -p > "$out/portrait.png"

# landscape: the layout changes, the emulation goes on
adb shell settings put system accelerometer_rotation 0
adb shell settings put system user_rotation 1
sleep 8
alive || { echo "the app died on rotation"; adb logcat -d > "$out/logcat.txt"; exit 1; }
adb exec-out screencap -p > "$out/landscape.png"

# a swipe on the middle of the screen, from $1 to $2 (percents of its height)
swipe() {
    local size
    size=$(tr '>' '\n' < "$out/screen.xml" | sed -n 's/.*bounds="\[0,0\]\[\([0-9]*\),\([0-9]*\)\]".*/\1 \2/p' | head -n 1)
    [ -n "$size" ] || return 0
    # shellcheck disable=SC2086
    set -- "$1" "$2" $size
    adb shell input swipe $(($3 / 2)) $(($4 * $1 / 100)) $(($3 / 2)) $(($4 * $2 / 100)) 400
}

# the element whose text is $1, touched, scrolled to if it is out of the screen (the CPC waits
# behind the menu and the settings: the screen is still, which uiautomator asks)
tap() {
    local bounds
    for try in 1 2 3 4 5 6 7 8; do
        adb shell rm -f /sdcard/screen.xml
        adb shell uiautomator dump /sdcard/screen.xml > "$out/dump.txt" 2>&1 || true
        adb shell cat /sdcard/screen.xml > "$out/screen.xml" 2>/dev/null || true
        bounds=$(tr '>' '\n' < "$out/screen.xml" | grep -F "text=\"$1\"" \
            | sed -n 's/.*bounds="\[\([0-9]*\),\([0-9]*\)\]\[\([0-9]*\),\([0-9]*\)\]".*/\1 \2 \3 \4/p' | head -n 1) || true
        if [ -n "$bounds" ]; then
            # shellcheck disable=SC2086
            set -- $bounds
            adb shell input tap $((($1 + $3) / 2)) $((($2 + $4) / 2))
            return
        fi
        case $try in
            3 | 4 | 5) swipe 70 30 ;;
            6 | 7) swipe 30 70 ;;
        esac
        sleep 2
    done
    # (an app that does not respond: what its main thread waits for)
    if adb root > /dev/null 2>&1; then
        sleep 2; adb wait-for-device
        adb shell 'cat $(ls -t /data/anr/* | head -n 1)' 2>/dev/null | grep -A 40 '^"main"' | head -n 50 || true
    fi
    echo "\"$1\" is not on the screen, which says:"
    tr '>' '\n' < "$out/screen.xml" | sed -n 's/.* text="\([^"][^"]*\)".*bounds="\([^"]*\)".*/  \1 \2/p'
    cat "$out/dump.txt"
    focus
    adb exec-out screencap -p > "$out/failed.png"
    adb logcat -d > "$out/logcat.txt"
    grep -E " (bemu|AndroidRuntime|ActivityTaskManager|ActivityManager) " "$out/logcat.txt" | grep -iE "bemu|ANR" | tail -n 40 || true
    exit 1
}

# the window the keys go to
focus() { adb shell dumpsys window | grep -E "mCurrentFocus|mFocusedApp" || true; }

# Back opens the menu; the settings, back to the game; fast forward
echo "before the Back key:"
focus
adb shell input keyevent KEYCODE_BACK
sleep 2
adb exec-out screencap -p > "$out/menu.png"
tap Settings
sleep 2
adb exec-out screencap -p > "$out/settings.png"
tap Green
tap "The monitor around the picture (phone held sideways)"
adb shell input keyevent KEYCODE_BACK
sleep 2
adb shell input keyevent KEYCODE_BACK
sleep 2
tap "Fast forward"
sleep 4
alive || { echo "the app died running fast"; adb logcat -d > "$out/logcat.txt"; exit 1; }
adb exec-out screencap -p > "$out/fast.png"
adb shell input keyevent KEYCODE_BACK
sleep 2
tap "Fast forward"

# a video of a few seconds, which another app is offered (its sound is silence: the emulator has none)
adb shell input keyevent KEYCODE_BACK
sleep 2
tap "Make a video"
# (a program encodes here, on 2 cores: it takes its time to start)
for _ in $(seq 1 30); do
    adb logcat -d -s bemu:I > "$out/logcat.txt"
    grep -q "filming, the encoders ready" "$out/logcat.txt" && break
    sleep 1
done
sleep 8
adb exec-out screencap -p > "$out/filming.png"
adb shell input keyevent KEYCODE_BACK
sleep 2
tap "End the video"
for _ in $(seq 1 30); do
    adb logcat -d -s bemu:I | grep -q "film: " && break
    sleep 1
done
adb logcat -d > "$out/logcat.txt"
grep -E "filmed: |filming" "$out/logcat.txt" || true
grep -E "bemu *: film: [1-9][0-9]* s, [1-9][0-9]* pictures" "$out/logcat.txt" || { echo "no video was made"; grep -iE "film|MediaCodec" "$out/logcat.txt" | tail -n 20; exit 1; }
# (one argument: adb joins several with spaces, and the phone's shell reads them again)
timeout 60 adb exec-out "run-as $package sh -c 'cat cache/videos/*.mp4'" > "$out/film.mp4"
tracks=$(grep -ao trak "$out/film.mp4" | wc -l)
[ "$(head -c 8 "$out/film.mp4" | tail -c 4)" = ftyp ] && grep -aq moov "$out/film.mp4" && [ "$tracks" -ge 2 ] \
    || { echo "the video is no MP4 with a picture and a sound: $(wc -c < "$out/film.mp4") bytes, $tracks tracks"; exit 1; }
sleep 2
adb exec-out screencap -p > "$out/sharing.png"
# (the apps offered go)
adb shell input keyevent KEYCODE_BACK
sleep 2

# back in time: the bar over the picture, and played on from there
adb shell input keyevent KEYCODE_BACK
sleep 2
tap Rewind
sleep 2
adb exec-out screencap -p > "$out/rewind.png"
tap "Play from here"
sleep 2
alive || { echo "the app died going back in time"; adb logcat -d > "$out/logcat.txt"; exit 1; }

# the menu's save, the home screen, and back to the program as it was left
adb shell input keyevent KEYCODE_BACK
sleep 2
tap Save
sleep 2
tap "1 · free"
sleep 2
adb shell input keyevent KEYCODE_BACK
sleep 2
tap Home
sleep 3
adb exec-out screencap -p > "$out/home.png"
tap Resume
sleep 4
adb exec-out screencap -p > "$out/resumed.png"
adb logcat -d -s bemu:I | grep -q "back $name: ok:" || { echo "the program did not come back"; adb logcat -d > "$out/logcat.txt"; exit 1; }

# the background (the machine saved), then back
adb shell input keyevent KEYCODE_HOME
sleep 3
adb shell am start -W -n "$package/.MainActivity"
sleep 5
alive || { echo "the app died coming back"; adb logcat -d > "$out/logcat.txt"; exit 1; }

# the app ended, then opened by the user: its home screen has the program, which comes back
adb shell input keyevent KEYCODE_HOME
sleep 3
adb shell am force-stop "$package"
adb shell am start -W -n "$package/.MainActivity"
sleep 5
tap Resume
sleep 4
alive || { echo "the app died with a program saved"; adb logcat -d > "$out/logcat.txt"; exit 1; }
adb exec-out screencap -p > "$out/reopened.png"
[ "$(adb logcat -d -s bemu:I | grep -c "back $name: ok:")" = 2 ] || { echo "the program did not come back once reopened"; adb logcat -d > "$out/logcat.txt"; exit 1; }

adb logcat -d > "$out/logcat.txt"
echo "--- the app's log"
grep -E " (bemu|AndroidRuntime) " "$out/logcat.txt" | tail -n 40 || true
if grep -E "FATAL EXCEPTION|panicked at" "$out/logcat.txt"; then
    echo "the app crashed"
    exit 1
fi
# a GPU kernel refused (the CRT asked of a GPU that cannot run it) shows a broken picture
if grep -E "refused the pipeline|A launch error happened" "$out/logcat.txt"; then
    echo "the GPU refused a kernel"
    exit 1
fi
grep -q "load $name: ok:" "$out/logcat.txt" || { echo "the disc was not loaded"; exit 1; }
grep -q "drawing with" "$out/logcat.txt" || { echo "nothing was drawn"; exit 1; }
echo "smoke test passed"
