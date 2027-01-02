# bemu-droid: bemu on Android

The bemu Amstrad CPC emulator as an Android app. The whole emulator stays in Rust. That covers the machine, the
CTM644 monitor drawn by the GPU, the sound, the media and their autorun. The app around it is a thin layer
of Kotlin and Jetpack Compose that shows the surface the emulator draws in, plus the touch controls.

```
bemu-droid/
├── rust/             the native library, libbemu_droid.so (a crate of its own, like bemu-web/)
│   ├── src/config.rs   the settings and the machine they make
│   ├── src/machine.rs  media, autorun, touch input, a frame at a time (tested on the host)
│   ├── src/runner.rs   the emulation thread: the machine, the surface, the sound
│   ├── src/gfx.rs      wgpu (Vulkan, else GLES) and bemu::display::Picture
│   ├── src/audio.rs    AAudio through cpal; the sound paces the emulation
│   ├── src/jni_api.rs  what org.bemu.droid.Native calls
│   └── build-android.sh
└── app/              the Android app (Kotlin, Compose)
```

## What it does

- **The home screen** has every program you opened, with the picture it was left on, or, of a game of the list, the picture of the game. The last one is at the top.
  - A program left (Menu > Home, another one opened, the app closed) is saved as it is, and a tap brings it back there, on
    the machine it ran on. "Start again" starts it from the beginning, its discs as the game wrote them; "Start with the
    original disc" forgets what was written.
  - Menu > Save and Menu > Load keep four more saves for each program, even in the middle of a load.
  - From seven programs on, they can be searched, and shown by kind: favourites, games, demos.
  - Favourites come first. A program can be renamed. Deleting a program deletes its saves, not the file it was opened from.
- **The disc drive and the keyboard heard**, as on the desktop, each with its switch in Settings. The drive's sounds (Thomas Bressel,
  TuxAPE, CC BY-NC 4.0) are downloaded the first time, 400 KB.
- **The keys of the trainers**: the discs of 77 of the 100 games ask about infinite lives, a level to start on... The keys they ask for
  are buttons too. They are those of the English keyboard, so a game of the list runs on an English CPC whatever the phone's language.
- **No waiting**: the boot, the tapes, and the discs of the games run as fast as the phone can, the drive alone heard, unless a key or the
  stick is held. The disc of a demo, or of a file the app knows nothing of, is left at its pace: music or a picture may go with it.
  Settings > "No waiting for a game to load" turns it off.
- **Something to start at once**: under the program left last, the home screen has the latest demos (of Demozoo with its key, else of
  Pouet; asked four times a day at most, the last ones known being shown without a network) and some of the 100 games checked that
  are not in the library, others each day. Settings > "Latest demos and games on the home screen" turns both off: nothing is then asked
  of the network before you search.
- **On the phone's home screen**: hold bemu's icon for the last four programs, or put one beside it (⋮ on the program >
  Put on the phone's home screen). A touch brings it back as it was left.
- **Finds demos and games online**: Home > Find online lists those of Demozoo (with a free API key) and Pouet, the NVG archive,
  CPCRulez and CPC Power, with their pictures. One button downloads and starts a program, and keeps it in the library. A demo starts
  without the touch controls, and one of the CPC+ on a 6128+, even when it also runs on a CPC.
- **100 games checked**: Find online > Games starts with a list of bemu's own ([`games/`](../games/README.md)), each game with a picture
  of it in bemu, and where its disc is. A game of that list, wherever its file comes from, brings the keys it asks for as buttons, and
  holds keys for the stick when it reads no joystick. The buttons moved while it runs are kept for it alone.
- **The monitor around the picture**, as an option (Settings > Display), the phone held sideways: a CTM644. The picture is then
  16% smaller.
- **In English and in French**, as the phone, or as chosen for the app in Android's settings (Android 13). What the sites and the
  CPC's programs say stays in their language. Texts: `app/src/main/res/values*/strings.xml`; `Words.kt` translates what the native
  side and the catalogues answer.
- **The pad of the GX4000** for a CPC+: its cross and its two buttons. A cartridge also gets the console's pause button (the P key).
- **Opens discs, tapes, cartridges and snapshots**: `.dsk`, `.hfe`, `.cdt`/`.tzx`/`.wav`/`.voc`, `.cpr`/`.xpr`/`.cro` and `.sna`, plus zip, 7z
  and tar.gz archives that hold them. You can open them with Open a file on the home screen, with "Open with" from a file
  manager, or by sharing from another app. A cartridge switches the machine to a 6128+. Drive A is a 3.5" one, as the demos of
  today expect; the second side of an old game's disc is one button away.
- **Autorun** (on by default). Once the machine has booted, the medium starts by itself, as you would start it:
  - A disc gets `RUN"` of its menu or loader, or `|CPM` for a CP/M system disc.
  - A tape gets `|TAPE` then `RUN"`.
  - A cartridge boots on its own.

  This is `bemu::autorun`, which the desktop also has (`--autorun`).
- **Games on several discs**: Menu > Discs shows drive A's discs at hand. Tap one to put it in the drive:
  the CPC keeps running and nothing is typed, as when a game asks for its next disc.
  - An archive that holds several discs brings them all: the first one is started, the others wait there.
  - "Insert another disc…" adds a disc from a file (or the discs of an archive) the same way.
  - A disc with two sides can be turned over, as in the CPC's 3" drive.
  - A disc taken out keeps what the game wrote on it. Reset starts the game again from its first disc.
- **The CTM644** (on by default): the colour monitor's picture is drawn by the GPU, using the same CRT model as the desktop
  and the web page. It needs Vulkan with compute shaders. Without them the picture is shown raw. If the phone is too
  slow, turn it off in the settings to get the raw picture, which is the cheapest. A CPC+ (or a cartridge) has its CM14.
- **The menu** pauses the CPC and holds everything there is to do with the program running: save and load, the
  keyboard, fast forward, the discs, the place of the controls, the picture shared with another app, reset, the settings,
  the monitor, the model, the CRTC (0, 1A, 1B, 2, 3 or 4) and the RAM (up to 4 MB), kept for the
  program that wants its own. Back opens it, as does the
  Select button of a gamepad. What restarts the CPC asks first.
- **The latest demos one after the other** ("Watch them all" beside them): each is downloaded while the one before is shown, says its
  name when it starts, and is followed after 5 minutes (2 or 10 in the settings; the time the CPC waits does not count), from the first
  again after the last. "Next demo" over the picture or in the menu, or the key of a remote control, does not wait; "Stay on this demo"
  ends it. A demo that needs a captcha or a web page is left out. Those shown are in the library.
- **For another phone** (Settings > Your programs): all the programs, with their saves, and the settings, in one zip file. Brought back,
  they join those there are: of a program that both have, the more recent of each save stays. The keys of the sites and the M4's SD card
  are not in it.
- **Videos to share** (Menu > Make a video, then "End" over the picture): an MP4 for another app, five minutes at most. It has the
  picture without the monitor (1536 by 1152, or 768 by 576 on a phone whose encoder is not fast enough) and the sound if it is on. It runs
  at a CPC's speed whatever the phone's: pauses, waits skipped and the fast forward are not in it.
- **Touch controls**: a stick, two fire buttons and a SPACE button, shown from the start, dimmed when left alone and hidden
  while a gamepad is used. Menu > Move the controls places each one, changes its size, and adds a button for any key
  of the CPC; portrait and landscape have their own places.
  Without them (Menu > Hide the joystick, for this program; Settings > Joystick on the screen, for all), nothing but the picture stays on the screen, to watch a demo.
- **The phone's sound** is taken while the CPC plays. A call, another app's music or the headphones unplugged open the menu, the
  CPC waiting there. With Settings > Sound off, the music of another app goes on.
- **Fast forward**: up to 8 times a CPC, as the phone can, without sound.
- **Rewind** (Menu > Rewind, or L2 held): the last two minutes under a slider, to play on from a moment of them. It is the debugger's
  way back (`bemu-rewind`), without the debugger. Changing the disc or restarting the CPC starts the past again.
- **M4 board, RulezCharge, UniDOS, PlayCity** (Settings > Advanced, all off by default). `|RZ` starts RulezCharge. It
  searches cpcrulez.fr and downloads games and demos onto the M4's SD card. On a `.dsk`, "Reset + Open .DSK" runs it.
  The SD card is the app's `m4sd` folder (`Android/data/org.bemu.droid/files/m4sd`), which you can see over USB.
  UniDOS sits above AMSDOS, and the M4's ROM goes in slot 127 so that drive A stays the floppy.
- **The screen follows the phone's orientation** (or keeps the one of the settings), and the emulation keeps running when
  it turns. In portrait, the picture is at the top and the controls are below it; in landscape they are over its sides.
- **The CPC keyboard** (the keyboard button, at the top) is drawn as the one of the machine chosen: the 464's dark keys with
  green, red and blue ones, the 664's sky blue, the grey 6128, the CPC+; its keycaps follow the language of the ROMs.
  In landscape it is whole, over the picture, which shows through; in portrait its two blocks are under the picture.
  - You can hold several keys at once.
  - SHIFT and CONTROL touched alone stay down for the next key; held, they serve every key until let go.
- **Hardware keyboards and gamepads**: a keyboard's keys map to the CPC's keys. On a gamepad:

  | Button | The CPC |
  |---|---|
  | D-pad, left stick | the joystick's directions |
  | A / B | fire (the one of a one-button joystick) / the second fire |
  | X / Y / Start / L1 | SPACE / ESC / RETURN / 1 |
  | R1, held | fast forward |
  | L2, held | rewind |
  | Select | the menu |

  With two gamepads, the first one used is joystick 1, the second joystick 2.
- **Performance diagnostics**: Settings > Advanced > Performance diagnostics shows the selected graphics adapter and backend,
  emulation and draw rates, and average CPU-side emulation, draw submission and pacing times. Let it run for a few
  seconds, then use Copy to share the measurements. Draw attempts may not result in a presented frame, and draw
  submission time is CPU-side and does not measure GPU execution time.
- **Live settings**: changing the monitor, sound, autorun, or touch vibration preserves the running CPC. Changing
  the model, CRTC, RAM, language, or extensions restarts it, once confirmed. Autorun changes apply the next time a medium is started.

## Building

You need:
- Rust, with the targets `rustup target add aarch64-linux-android x86_64-linux-android`
- `cargo install cargo-ndk`
- The Android SDK with the NDK (`sdkmanager "platforms;android-35" "build-tools;35.0.0" "ndk;27.2.12479018"`)
- JDK 17 or newer (Gradle 9.5; it is pinned below 9.6 because AGP 8.13 needs it)
- `make setup` installs the Android SDK, NDK, cargo-ndk and the Rust targets (into ~/Library/Android/sdk)

```sh
cd bemu-droid
echo "sdk.dir=$ANDROID_HOME" > local.properties
./gradlew assembleDebug        # or assembleRelease
```

`app/build/outputs/apk/` then holds the APK.

For a debuggable app on a USB-connected, authorized phone, run:

```sh
cd bemu-droid
make debug
```

This builds the APK with an optimized Rust core, installs it as `org.bemu.droid.debug` alongside the release app,
launches it and streams its logcat output until Ctrl-C.  Every 10 s it logs a `perf:` line (frames/s, emulation and draw ms). `make profile` records 15 s of the running app with simpleperf into profile.txt. It has separate settings, saved state and app-owned files;
load the same workload in the debug app when comparing performance. It does not uninstall or replace the release.
To save the stream, run `make debug 2>&1 | tee bemu-debug.log` and stop it with Ctrl-C. Logs can contain information
about the device and files opened; review them before sharing.
The target builds `arm64-v8a` by default; override `BEMU_ABIS` for another device. If needed, set `ADB` to the
platform-tools executable and `ANDROID_SERIAL` to select a device. The build still requires the SDK, NDK, Rust
Android target and cargo-ndk listed above. Device CPU profiling uses the same procedure below with package
`org.bemu.droid.debug` and the matching local symbols in `rust/target/android-symbols/`.

- Gradle runs `rust/build-android.sh` first, which puts `libbemu_droid.so` (always optimised, since a debug emulator is
  too slow) in `app/src/main/jniLibs`. Two options change this:
  - `BEMU_ABIS="arm64-v8a"` limits the ABIs, which makes the build quicker.
  - `-PskipCargo` skips the Rust build when the libraries are already there.
- The release APK is signed with the key named by `ANDROID_KEYSTORE_FILE`, `ANDROID_KEYSTORE_PASSWORD`,
  `ANDROID_KEY_ALIAS` and `ANDROID_KEY_PASSWORD` when they are set. Otherwise it uses the debug key.
- `cd rust && cargo test --no-default-features` tests the machine on the host. This covers the settings, media,
  autorun and touch input, without the GPU's CRT, whose host build downloads LLVM.

The CI (`.github/workflows/build.yml`) builds the app and tests it:
- The `android` job runs the Kotlin unit tests and the host tests. It uploads the `bemu-android` artifact:
  - `bemu-droid.apk` (universal);
  - `bemu-droid-arm64.apk` (about half the size, for most phones);
  - `bemu-droid-oryon.apk` (arm64, tuned for the Snapdragon 8 Elite's Oryon cores, e.g. the Realme GT 8 Pro:
    `BEMU_TARGET_CPU=oryon-1`, see `rust/build-android.sh`; it may crash on other phones);
  - `bemu-droid.aab` (for Google Play).

  `bemu-droid-debug.apk` is the `android-debug` artifact: it is not in the releases.
- The `android-smoke` job installs the debug APK on an Android emulator and opens a disc as "Open with" would. It
  checks that the disc starts by itself, in both orientations and back from the background, that the menu, the settings
  and fast forward answer, that a program left comes back (from the home screen, and once the app was ended), with no crash. Its
  screenshots and log are the `android-smoke` artifact. The emulator draws with GLES, so the picture is raw:
  the CTM needs a phone with Vulkan.
- The `android-profile-symbols` artifact contains unstripped Rust libraries for profiling; use the symbols from the
  same CI run as the APK.

### Profiling Android CPU time

Release APKs allow profiling from an authorized Android debugging shell on Android 10 or later; the app is not
debuggable. This allows CPU sampling with minimal instrumentation instead of adding a timer to every emulated tick.
Profiles can include information about the running program and device: only share them with someone you trust.

With the matching APK running on a USB-debugging-enabled phone, download `android-profile-symbols` from its CI run and
unzip it to a directory named `symbols`. On a computer with the Android NDK and `adb` on `PATH`, run:

```sh
mkdir bemu-profile
cd bemu-profile
"$ANDROID_NDK_HOME/simpleperf/app_profiler.py" -p org.bemu.droid \
  -r "-e task-clock:u -f 200 --duration 20 -g" -lib /absolute/path/to/symbols
"$ANDROID_NDK_HOME/simpleperf/report.py" -g > report.txt
```

Keep the emulator visible and running the workload throughout the capture. The report separates sampled CPU time
by thread and function; focus on the `bemu` emulation thread. The `perf.data`, `binary_cache/` and `report.txt`
are saved in the current directory. Repeat under the same workload with CTM enabled and disabled. CPU sampling
does not measure GPU execution or time a thread spends waiting, and the sample percentages are estimates.
`app_profiler.py` may pull system libraries from the phone; the matching unstripped app libraries are required
for useful Rust symbols. Do not mix symbols and APKs from different builds.

### Signing CI releases

Android only updates an installed app when the new APK has the same signing certificate. CI requires a persistent
release key for pushes that publish the development build or a tagged release. Other CI builds can use a temporary
debug key, which is not suitable for updating an installed release.

To create a new key on macOS with Java and the authenticated GitHub CLI installed, run the following locally. The
password and keystore are stored in a private folder and are not printed or added to the repository:

```sh
(
set -eu
umask 077
mkdir -m 700 "$HOME/bemu-android-signing"
openssl rand -hex 32 > "$HOME/bemu-android-signing/password.txt"
keytool -genkeypair -v -keystore "$HOME/bemu-android-signing/release.jks" \
  -storetype PKCS12 -alias bemu -keyalg RSA -keysize 3072 -validity 10000 \
  -dname "CN=bemu Android" \
  -storepass:file "$HOME/bemu-android-signing/password.txt" \
  -keypass:file "$HOME/bemu-android-signing/password.txt"
base64 -i "$HOME/bemu-android-signing/release.jks" | gh secret set ANDROID_KEYSTORE_BASE64 --repo rgiot/bemu
gh secret set ANDROID_KEYSTORE_PASSWORD --repo rgiot/bemu < "$HOME/bemu-android-signing/password.txt"
printf %s bemu | gh secret set ANDROID_KEY_ALIAS --repo rgiot/bemu
gh secret set ANDROID_KEY_PASSWORD --repo rgiot/bemu < "$HOME/bemu-android-signing/password.txt"
)
```

Only generate a key if there is no existing release key to preserve. Keep the keystore and password backed up
securely: GitHub secrets cannot be read back, and losing the key prevents future in-place updates. Never commit
them. The command refuses to overwrite an existing signing directory. If uploading a secret fails, use the existing
files to retry the `gh secret set` commands rather than generating a new key. If a previously installed APK was
signed with a different key, it must be uninstalled before the first
installation with the new key; uninstalling can delete app data, so back up anything important first. Subsequent
release APKs signed with the same key can be installed as updates. Use `bemu-droid.apk` or `bemu-droid-arm64.apk`,
not the temporary-key debug APK.

## Licence

bemu's source code, this app's included, is under the MIT or the Apache-2.0 licence. The APK links
the HxC floppy library (HFE images, GPL-3.0-only), so **the APK is distributed under the GNU GPL,
version 3** (see `../NOTICE.md`). It must be given away, not sold, because of the terms of the CPC's
ROMs and of a part of HxC.

Settings > Licences & credits shows what the emulation is based on (see the credits in `../README.md`) and lists everything in the app that is not bemu's own, with its licence. That
covers the ROMs, the C libraries inside HxC, the Rust crates, LLVM's libc++, AndroidX, Compose and
Kotlin. The list comes from `crates/bemu-ui/licenses.json` (written by `tools/licenses.py`), which the
build copies into the APK's assets along with `NOTICE.md` and the licences.
