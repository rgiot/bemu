# Keyboard shortcuts: survey and proposal

Survey of the default shortcuts of other emulators and of the IDE debuggers, and a proposal of
default shortcuts for bemu per platform. Surveyed in December 2026.

Conventions:

- `?`: no source could be read for this cell. `none`: the source was read and gives no key.
- `(unverified)`: written from memory, not read in a source during this survey.
- `Mod`: Ctrl on Windows, Linux and the web; Cmd on macOS.

## 1. bemu before

What bemu had when the survey was made; section 5 is what it has now. From `crates/bemu-commands/menu-ui.csv` (column "Shortcut"):

| Key | Command | Function |
|-----|---------|----------|
| F4 (window close) | `exit` | Close the emulator |
| F5 | `drive-a-flip-disc` | Flip the disc of drive A |
| Shift+F5 | `drive-b-flip-disc` | Flip the disc of drive B |
| F6 | `overlay-toggle` | Show CRTC / Gate Array writes |
| F7 | `snapshot-quick-save` | Quick snapshot |
| F8 | `debug-pause-toggle` | Pause or resume |
| Shift+F8 | `multiface-stop` | Multiface II stop button |
| F9 | `video-rendering-next` | Next monitor rendering |
| F10 | `speed-max-toggle` | Maximum or normal speed |
| F11 | `video-fullscreen-toggle` | Fullscreen |
| F12 | `keyboard-mapping-toggle` | Symbolic / positional mapping |
| Ctrl+V | `autotype-paste` | Type the clipboard on the CPC |
| Ctrl+Shift+P | `palette-open` | Command palette |
| Ctrl+Shift+B | `debug-back-instruction` | Step back one instruction |
| Ctrl+Shift+R | `debug-back-breakpoint` | Step back to the previous breakpoint |

### Host keys that belong to the CPC

The host-to-CPC key tables are in `crates/bemu-core/src/input.rs` (`HostKey`, `HOST_KEY_MAP`,
`POSITIONAL_MAP`); `crates/bemu-input` only holds the CPC matrix (`CpcKey`).

| Host key | CPC key |
|----------|---------|
| Letters, digits, Space, punctuation keys, the ISO key left of Z | The same keys (symbolic or positional) |
| Enter, Tab, CapsLock, Escape, arrows | RETURN, TAB, CAPS LOCK, ESC, cursor keys |
| Backspace / Delete | DEL / CLR |
| Left and right Shift | SHIFT |
| Left and right Ctrl | CONTROL |
| Left and right Alt | COPY |
| Numeric keypad 0-9, `.`, Enter | f0-f9, `.`, ENTER |
| F1, F2, F3 | f1, f2, f3 (for hosts without a keypad) |

Consequences:

- Host F1-F3 are CPC keys; host F4 to F12 are not mapped to the CPC (F5-F10 and F12 are in
  `HostKey` as emulator keys; F4 and F11 are not in `HostKey`). Insert, Home, End, PageUp and
  PageDown are not mapped either.
- A bare F-key bound to a command is taken away from the CPC: only F4-F12 can be bound bare.
- Ctrl is the CPC's CONTROL and Alt is the CPC's COPY: a chord with Ctrl or Alt also presses
  that CPC key unless the UI swallows it (Alt+Enter is COPY+RETURN for the CPC). To check when
  the chords are implemented.
- egui 0.38.1 (`egui::Key`) has F1-F35, Insert, Home, End, PageUp, PageDown, ScrollLock; it has
  no Pause and no PrintScreen key, so these two cannot be bound.

## 2. Survey

### Emulation and application functions

| Function | WinAPE | ACE-DL | CPCEC | Caprice32 | Arnold | JavaCPC | Retro Virtual Machine | Sugarbox v2 | MAME | ZEsarUX | VICE | Fuse |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Run / pause | F9 run, F7 pause | ? | Pause | none (F1 GUI pauses) | none | Pause | ? | F5 (debugger) | F5 pause | none | Alt+P | Pause |
| Reset (soft / hard) | Ctrl+F9 | ? | Ctrl+F5 | F5 | F5 (Windows), F1 (SDL) | Ctrl+F9 | ? | none | F3 / Shift+F3 | menu | Alt+F9 / Alt+F12 | F5 |
| Open file / insert disc | Ctrl+F1 disc A, Ctrl+F2 disc B, Ctrl+F3 cartridge, Ctrl+F4 tape | ? | F3 any file, F7 disc A, Shift+F7 disc B, F8 tape | none (F1 GUI) | F6 disc A, F7 disc B, F3 tape | Ctrl+F1 disc A, Ctrl+F2 disc B, Ctrl+F3 tape, PageUp load | ? | none | Tab menu | F9 smart load | Alt+A smart attach, Alt+8 drive 8, Alt+T tape | F3 open, F7 tape |
| Quick save state | F6 save snapshot, Ctrl+F6 update | ? | F2 save, Ctrl+F2 save again | Shift+F3 | F4 | none | ? | none | Shift+F6 (F6 with slot) | none | Alt+F11 (Alt+S save) | F2 |
| Quick load state | F5 load snapshot | ? | Ctrl+F3 load again | Shift+F4 | F2 | Ctrl+F6 chooser | ? | none | Shift+F7 (F7 with slot) | none | Alt+F10 (Alt+L load) | none (F3 open) |
| Screenshot | Ctrl+F7 | ? | F12 | F3 | PrintScreen (SysRq) | Ctrl+F11 | ? | F12, Shift+F12 with shaders | F12 | none | Pause | none |
| Fullscreen | F10 | ? | Alt+Return | F2 | F2 (SDL) | Alt+Enter | ? | Alt+Enter (SDL), F1 (Qt) | Alt+Enter | none | Alt+D | F11 |
| Turbo / max speed | none | ? | F6 (real time on/off) | F9 | none | Ctrl+Shift+F4 | ? | none | F10 throttle; Insert (Windows) or PageDown (SDL) held | none | Alt+W | none |
| Swap or flip disc | Shift+F1 flip A, Shift+F2 flip B, Ctrl+Shift+F3 swap | ? | menu | Shift+F5 next disc A | none | none | ? | menu | none | none | Alt+N next of flip list | none |
| Tape play | none | ? | none | F4 | none | Ctrl+F5 tape deck window | ? | none | F2 (Shift+F2 stop) | none | none | F8 |
| Joystick emulation toggle | none | ? | Ctrl+F4 | F7 | none | none | ? | none | none | none | Alt+Shift+J (Alt+J swap ports) | none |
| Open menu / GUI | F12 settings (toolbar hint) | F12 | F10 (SDL2 builds), F1 help | F1 | none | Ctrl+F12 menu, Ctrl+F10 options | ? | none | Tab | F5 | Alt+O settings | F1 (F4 options) |
| Open debugger | F7 (pause), F3 assembler | ? | F9 | Shift+F2 dev tools, F12 debug mode | none | none | ? | none | `` ` `` (with -debug) | menu | Alt+H monitor | menu |
| Command palette | none | ? | none | none | none | none | ? | none | none | none | none | none |
| Paste text | Ctrl+F11 | ? | none | F11 | none | F11 | ? | menu | Shift+ScrollLock | none | Alt+Insert | none |
| Quit | none | ? | none | F10 | F10 (Windows), F4 (SDL) | none | ? | none | Escape | none | Alt+Q | F10 |

Notes:

- WinAPE: values decoded from the menu resources of `WinApe.exe` (version not determined). Both
  "Load Snapshot" and "Auto Type" decode as F5; one of the two is doubtful.
- ACE-DL: its page only gives F12 (menu), F6 (memory explorer), Shift+F6 (graphics explorer).
- Caprice32: Shift+F1 virtual keyboard, F6 Multiface stop, F8 FPS, Shift+F7 Phazer.
- CPCEC: F4 sound, F5 firmware choice, F9+Shift indicators, F11 colour mode, Ctrl+F11 scanlines.
- VICE: on macOS every `Alt` above is `Command` (same file, `!if MACOS` branches).
- MAME: UI keys work only after ScrollLock (the "UI mode key") on machines with a keyboard.
- Caprice Forever and Retro Virtual Machine: no readable source (closed, their sites not reachable).

### Debugger

| Function | WinAPE | CPCEC | Arnold (Windows) | Sugarbox v2 | MAME (Qt debugger) | ZEsarUX | VICE (monitor) | VS Code | Visual Studio | Chrome DevTools |
|---|---|---|---|---|---|---|---|---|---|---|
| Continue / run-pause | F9 run, F7 pause | Escape resumes | F5 run | F5 | F5 run, F12 run and hide | N run | text commands | F5 continue, F6 pause | F5 (unverified) | F8 or Ctrl+`\` |
| Step into | F7 | Space | F10 | F11 | F11 | Enter | `step` | F11 (Alt+F11 in a browser on Windows) | F11 (unverified) | F11 or Ctrl+`;` |
| Step over | F8 | Return | none | F10 | F10 | O | `next` | F10 | F10 (unverified) | F10 or Ctrl+`'` |
| Step out | none | U | none | Shift+F11 | Shift+F11 | none | `return` | Shift+F11 | Shift+F11 (unverified) | Shift+F11 or Ctrl+Shift+`;` |
| Run to cursor | F4 | R | none | none | F4 | U | `until` | none by default | Ctrl+F10 | Ctrl+click on the line |
| Toggle breakpoint | F5 | `.` | none | F9 | F9 (Shift+F9 enable) | L | `break` | F9 | F9 (unverified) | Ctrl+B |
| Step back / rewind | none | none | none | none | Shift+F4 (UI: last rewind state) | none | none | none by default (`stepBack`, `reverseContinue`) | ? | none |
| Restart / reset | Ctrl+F9 | Ctrl+F5 | F5 (main window) | none | F3 / Shift+F3 | none | none | Ctrl+Shift+F5 | Ctrl+Shift+F5 | none |
| Command palette | none | none | none | none | none | none | none | Ctrl+Shift+P (not in Firefox), F1 | ? | Ctrl+Shift+P |
| Open file | none | none | none | none | none | none | none | ? | ? | Ctrl+O or Ctrl+P |

Notes:

- ACE-DL, Caprice32, JavaCPC, Fuse: no debugger key found in the sources read (ACE-DL's page
  gives F7 step and F9 continue for its BASIC debugger only). Retro Virtual Machine: `?`.
- Chrome DevTools on macOS: Cmd instead of Ctrl (Cmd+`\`, Cmd+`'`, Cmd+`;`, Cmd+Shift+`;`).
- Visual Studio: only Ctrl+F10 and Ctrl+Shift+F5 are sourced, from Microsoft's "Visual Studio
  Keymap" for VS Code, which lists the keys that differ from VS Code's; learn.microsoft.com
  was not reachable.

## 3. Sources

| Program | Source read |
|---------|-------------|
| WinAPE | `WinApe.exe` in `WinAPE.7z` of github.com/romjacket/WinAPE: `ShortCut` values of the menu items and toolbar hints. cpcwiki.eu and cpcrulez.fr refused the fetch (HTTP 403) |
| ACE-DL | https://roudoudou.com/ACE-DL/ and https://roudoudou.com/ACE-DL/documentation/memory_explorer.html |
| CPCEC | https://raw.githubusercontent.com/cpcitor/cpcec/master/cpcec.txt (history up to 20260303) |
| Caprice32 | github.com/ColinPitrat/caprice32: `src/keyboard.cpp` (default `CAP32_*` keys), `doc/man6/cap32.6` |
| Caprice Forever | not sourced |
| Arnold | github.com/burzumishi/arnold: `src/win/cpcemu.c` (`Shortcuts[]`), `src/win/debugger.c`, `src/unix/keyboard_sdl.c`, `readme.txt` |
| JavaCPC | github.com/pedgarcia/javacpc-src (version 6.6/6.7, 2009): `src/jemu/ui/JEMU.java` |
| Retro Virtual Machine | not sourced (www.retrovirtualmachine.org not reachable) |
| Sugarbox | https://raw.githubusercontent.com/Tom1975/SugarboxV2/master/docs/USAGE.md |
| MAME | github.com/mamedev/mame: `docs/source/usingmame/defaultkeys.rst`, `src/osd/modules/debugger/qt/windowqt.cpp`, `mainwindow.cpp` |
| ZEsarUX | github.com/chernandezba/zesarux: `src/menu/menu_items.c` (help text), `src/menu/menu_debug_cpu.c` (key legend), `src/FAQ` |
| VICE | github.com/VICE-Team/svn-mirror: `vice/data/hotkeys/hotkeys*.vhk`, `vice/doc/vice.texi` (monitor commands) |
| Fuse | https://raw.githubusercontent.com/speccytools/fuse/master/man/fuse.1 |
| VS Code | github.com/microsoft/vscode: `src/vs/workbench/contrib/debug/browser/debugCommands.ts`, `debugEditorActions.ts`, `src/vs/workbench/contrib/quickaccess/browser/commandsQuickAccess.ts` |
| Visual Studio | `package.json` of github.com/microsoft/vscode-vs-keybindings (partial, see note) |
| Chrome DevTools | github.com/GoogleChrome/developer.chrome.com: `site/en/docs/devtools/shortcuts/index.md` |

The lists of keys reserved by the browsers and by macOS used below are the ones given with the
request (F5, F11, F12, Ctrl+T/W/N/R/L, Ctrl+Shift+R/I on the web; F11 = Show Desktop,
Cmd+Q/H/M on macOS); they were not read in a source here, except that VS Code's source says
that browsers on Windows use F11 for full screen and that Ctrl+Shift+P is not bound in Firefox.

## 4. Consensus

Counted over the sourced CPC emulators (WinAPE, CPCEC, Caprice32, Arnold, JavaCPC, Sugarbox;
ACE-DL where it says something), then over all programs.

| Function | CPC emulators | All programs | Conflicts |
|---|---|---|---|
| Run / pause | Pause key (CPCEC, JavaCPC); F9/F7 (WinAPE); F5 (Sugarbox) | F5 (Sugarbox, MAME, Arnold debugger, VS Code, Visual Studio); Pause (CPCEC, JavaCPC, Fuse); F8 (Chrome) | F5 is reset in Caprice32, Arnold and Fuse; F5 reloads the page in a browser; Pause is not in egui |
| Step into | No majority: F7 (WinAPE), Space (CPCEC), F10 (Arnold), F11 (Sugarbox) | F11 (Sugarbox, MAME, VS Code, Chrome) | F11 is fullscreen in Fuse and in browsers, Show Desktop on macOS |
| Step over | No majority: F8 (WinAPE), Return (CPCEC), F10 (Sugarbox) | F10 (Sugarbox, MAME, VS Code, Chrome) | F10 is quit in Caprice32, Arnold and Fuse, fullscreen in WinAPE, menu in CPCEC |
| Step out | Shift+F11 (Sugarbox), U (CPCEC) | Shift+F11 (Sugarbox, MAME, VS Code, Chrome) | none |
| Run to cursor | F4 (WinAPE), R (CPCEC) | F4 (WinAPE, MAME); Ctrl+F10 (Visual Studio) | F4 is tape play in Caprice32, save snapshot in Arnold |
| Toggle breakpoint | F9 (Sugarbox), F5 (WinAPE), `.` (CPCEC) | F9 (Sugarbox, MAME, VS Code) | F9 is run in WinAPE, speed in Caprice32, debugger in CPCEC |
| Step back / rewind | none | none (MAME Shift+F4 only) | no convention to follow |
| Reset | F5 family: F5 (Caprice32, Arnold), Ctrl+F5 (CPCEC); Ctrl+F9 (WinAPE, JavaCPC) | F5 (Caprice32, Arnold, Fuse) | F5 is run in the IDE family; Ctrl+Shift+F5 is "restart" in VS Code and Visual Studio |
| Open file / insert disc | No majority (Ctrl+F1, F3, F7, F6) | No majority; Ctrl+O in Chrome DevTools | F1-F3 are CPC keys in bemu |
| Quick save state | No majority (F6, F2, Shift+F3, F4) | F2 (CPCEC, Fuse); Shift+F-key in Caprice32 and MAME | none |
| Quick load state | No majority (F5, Ctrl+F3, Shift+F4, F2) | Shift+F7 (MAME), Shift+F4 (Caprice32), Alt+F10 (VICE) | none |
| Screenshot | F12 (CPCEC, Sugarbox); F3 (Caprice32); Ctrl+F7 (WinAPE); Ctrl+F11 (JavaCPC) | F12 (CPCEC, Sugarbox, MAME) | F12 opens the browser's developer tools |
| Fullscreen | Alt+Enter (CPCEC, JavaCPC, Sugarbox SDL); F2 (Caprice32, Arnold); F10 (WinAPE) | Alt+Enter (4 with MAME); F11 (Fuse) | Alt is COPY on the CPC; F11 is reserved on the web and on macOS |
| Turbo / max speed | No majority: F6 (CPCEC), F9 (Caprice32), Ctrl+Shift+F4 (JavaCPC) | No majority (MAME F10, VICE Alt+W) | F9 and F10 go to the debugger |
| Swap or flip disc | Shift+F1 / Shift+F2 (WinAPE); Shift+F5 next disc (Caprice32) | No majority | Shift+F1 is a CPC key chord in bemu; Shift+F5 reloads the page in a browser (unverified) |
| Tape play | F4 (Caprice32) | No majority (F4, F2 MAME, F8 Fuse) | none |
| Joystick emulation toggle | F7 (Caprice32), Ctrl+F4 (CPCEC) | No majority | none |
| Open menu / GUI | F1 (Caprice32; help in CPCEC); F10 (CPCEC SDL2); F12 (ACE-DL, WinAPE settings) | F1 (Caprice32, Fuse) | F1 is the CPC's f1 in bemu; F10 goes to the debugger |
| Open debugger | No majority: F7 (WinAPE), F9 (CPCEC), Shift+F2 / F12 (Caprice32) | No majority | none |
| Command palette | none | Ctrl+Shift+P (VS Code, Chrome DevTools) | Not bound by VS Code in Firefox |
| Paste text | F11 (Caprice32, JavaCPC), Ctrl+F11 (WinAPE) | F11 family | F11 goes to the debugger; Ctrl+V is the host convention |
| Quit | F10 (Caprice32, Arnold) | F10 (Caprice32, Arnold, Fuse) | F10 goes to the debugger; Alt+F4 and Cmd+Q are the host conventions |

Summary: the CPC emulators agree with each other only on Alt+Enter (fullscreen), F12
(screenshot), F5 (reset) and F11 (paste). The debugger keys of Sugarbox and MAME are already the
IDE family (F5, F9, F10, F11, Shift+F11).

## 5. bemu's shortcuts

Section 5 of the first survey proposed bare F-keys (F5 run, F10 step over...). It is replaced
by what follows, after two decisions:

- **Host F1 to F10 are the CPC's numeric keys** (F1-F9: f1-f9, F10: f0). A bare F1-F10 is never
  a shortcut. Only F11 and F12 are free bare.
- **Right Alt is the emulator's modifier**, written `Emu` below: a key the CPC does not have.
  Left Alt stays the CPC's COPY, both Ctrl keys its CONTROL. On macOS `Emu` is right Option;
  the web page sees right Alt as `AltRight` (`AltGraph` on some layouts) and treats it the same.
  Right Alt is taken from the CPC keyboard entirely: it is no longer COPY, and it presses no
  CPC key.
- On a layout where right Alt is AltGr (AZERTY, QWERTZ...), the characters typed with AltGr
  are still sent as text to the fields of the interface; for the CPC, the "as typed" keyboard
  mapping keeps reading the character the system gives, so AltGr characters still reach it.
  Only the chords below are taken, and not where the layout types a character the CPC has (any
  ASCII one, and the pound sign) with that key: the character wins (AltGr+6 is the `|` of an
  AZERTY keyboard).
- Ctrl and left Alt chords are not used for the emulator (they press CONTROL and COPY on the CPC): everything goes through `Emu`. The host's own conventions that
  cannot be moved stay as they are (Alt+F4 on Windows, Cmd+Q on macOS).

- **`Emu` is needed only where the keys are the CPC's**: when the keyboard focus is on the
  emulation's picture (the main window, or the Screen pane once windows are docked in it). In
  a window or a pane that does not show the picture (Disassembly, Memory, Breakpoints...), the
  keys are not the CPC's, so the chords work without `Emu`: F5 runs, F10 steps over, F9
  toggles a breakpoint. Only the chords whose key is not a character lose their modifier
  (F-keys, Enter): letters and digits are typed in the fields of these windows, so `Emu+P`
  stays `Emu+P`. With `Emu`, every chord works everywhere.

- **A button shows the shortcut of its action**: every button, icon or checkbox of a window
  that runs a command (Step over in the Z80 window, Run / pause in Disassembly, the tape's
  keys...) says the command's chord in its hover text, as the menu item of the same command
  does. One helper draws these buttons (`widgets::command_button`), so the chord shown is
  always the one bound, rebinding included; in a window without the picture it shows the bare
  key.

The debugger keeps the IDE family's keys: bare in the debugger's windows, behind `Emu` on the
picture.

| Function | Command | Default (all platforms) | Notes |
|---|---|---|---|
| Run / pause | `debug-pause-toggle` | Emu+F5, Emu+F8 | IDE family; F8 is the key bemu had |
| Step over | `debug-step-over` | Emu+F10 | IDE family |
| Step into | `debug-step-in` | Emu+F11, F11 | IDE family; bare F11 where the system leaves it (not macOS, not the web) |
| Step out | `debug-step-out` | Emu+Shift+F11 | IDE family |
| Toggle breakpoint | `breakpoint-toggle` | Emu+F9 | IDE family |
| Run to cursor | `debug-run-to-address` | Emu+Shift+F10 | Asks an address until a "cursor" command exists |
| Step back one instruction | `debug-back-instruction` | Emu+B | |
| Step back to the previous breakpoint | `debug-back-breakpoint` | Emu+Shift+B | |
| Soft reset | `machine-reset-soft` | Emu+Shift+F5 | "Restart" of the IDEs; never a bare key |
| Open file | `file-open` | Emu+O | |
| Quick save state | `snapshot-quick-save` | Emu+F7 | |
| Screenshot | `screenshot-save` | F12, Emu+F12 | F12: CPCEC, Sugarbox, MAME; the web has Emu+F12 only |
| Fullscreen | `video-fullscreen-toggle` | Emu+Enter | Alt+Enter of the emulators, with the modifier that is not a CPC key |
| Turbo / max speed | `speed-max-toggle` | Emu+F4 | |
| Flip disc A / B | `drive-a-flip-disc`, `drive-b-flip-disc` | Emu+F1, Emu+Shift+F1 | WinAPE's F1 family |
| Overlay | `overlay-toggle` | Emu+F6 | Key bemu had |
| Next rendering | `video-rendering-next` | Emu+F2 | |
| Keyboard mapping | `keyboard-mapping-toggle` | Emu+K | |
| Multiface stop | `multiface-stop` | Emu+Shift+F8 | Key bemu had |
| Show / hide the menu bar | `ui-menu-toggle` | Emu+M | |
| Menus from the keyboard | (the menu bar) | Emu alone, then letters and arrows | The Alt convention of Windows and Linux, on the key that is free |
| Command palette | `palette-open` | Emu+P | |
| Paste as typing | `autotype-paste` | Emu+V | |
| Debugger views | `view-disassembly`... | Emu+1 to Emu+9 | Disassembly, Memory, Z80, Breakpoints, Watch, Stack, Screen memory, Symbols, History; most are characters on an AZERTY keyboard |
| Source windows | `view-assembler`, `view-build`, `view-basic-editor`, `view-csl-script` | Emu+E, Emu+Shift+E, Emu+L, Emu+C | The Code menu; L for listing |
| Quit | `exit` | Emu+Q | Plus the system's own (Alt+F4, Cmd+Q) |

Every one can be changed in Help > Keyboard shortcuts (kept as `shortcuts` in the preferences,
the ones changed only). Not bound by default: hard reset, insert disc, swap drives, tape play,
quick load and a joystick toggle (the last two have no command yet).

In a window without the picture, read every `Emu+F-key` and `Emu+Enter` of the table as the
key alone too (F5, F8, F10, F11, Shift+F11, F9, F7, F4...).

Every chord is the same on Windows, Linux, macOS and the web: `Emu` chords are neither the
browser's nor the system's. Right Alt
is told apart from left Alt by its place (winit's `AltRight`, the page's `event.code`). Still to
check by hand on Windows, macOS and Wayland: that nothing takes right Alt before the window.
