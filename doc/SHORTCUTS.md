# Keyboard shortcuts: survey and proposal

Survey of the default shortcuts of other emulators and of the IDE debuggers, and a proposal of
default shortcuts for bemu per platform. Surveyed in December 2026.

Conventions:

- `?`: no source could be read for this cell. `none`: the source was read and gives no key.
- `(unverified)`: written from memory, not read in a source during this survey.
- `Mod`: Ctrl on Windows, Linux and the web; Cmd on macOS.

## 1. bemu today

From `doc/menu-ui.csv` (column "Shortcut"):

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

## 5. Proposal for bemu

Rules:

- Debugger keys are the IDE family on desktop. F8 stays a second key for run/pause (Chrome
  DevTools, and bemu's current key), so the web keeps a key when F5 is the browser's.
- Bare keys only on F4-F12. F1-F3 stay CPC keys.
- A function that loses its F-key keeps it with Shift when that chord is free (rendering:
  Shift+F9, keyboard mapping: Shift+F12).
- No Ctrl+Alt chords (AltGr is Ctrl+Alt on Windows).

| Function | Command | Default (Windows / Linux) | macOS | Web | Reason |
|---|---|---|---|---|---|
| Run / pause | `debug-pause-toggle` | F5, F8 | F5, F8 | F8 | F5: IDE family, Sugarbox, MAME; F8: Chrome DevTools and current key; F5 reloads the page |
| Step over | `debug-step-over` | F10 | F10 | F10 | IDE family, Sugarbox, MAME |
| Step into | `debug-step-in` | F11 | Cmd+`;` | Alt+F11 | IDE family; macOS: Chrome DevTools' second key (F11 = Show Desktop); web: VS Code's key in a browser |
| Step out | `debug-step-out` | Shift+F11 | Cmd+Shift+`;` | Shift+F11 | IDE family; macOS: Chrome DevTools' second key |
| Toggle breakpoint | `breakpoint-toggle` | F9 | F9 | F9 | IDE family, Sugarbox, MAME |
| Run to cursor | `debug-run-to-address` (asks an address; no "cursor" command yet) | Ctrl+F10 | Cmd+F10 | Ctrl+F10 | Visual Studio |
| Step back one instruction | `debug-back-instruction` | Ctrl+Shift+B | Cmd+Shift+B | Ctrl+Shift+F8 | No convention; current key kept; web: next to F8 |
| Step back to the previous breakpoint | `debug-back-breakpoint` | Ctrl+Shift+R | Cmd+Shift+R | Ctrl+F8 | No convention; current key kept; Ctrl+Shift+R reloads the page; web: F8 run, Ctrl+F8 run backwards |
| Soft reset | `machine-reset-soft` | Ctrl+Shift+F5 | Cmd+Shift+F5 | none (palette) | F5 family of the CPC emulators, "restart" of VS Code and Visual Studio; never a bare key |
| Hard reset | `machine-reset-hard` | none (palette) | none | none | Destructive, no consensus |
| Open file | `file-open` | Ctrl+O | Cmd+O | Ctrl+O | Host convention; the emulators have no common key |
| Insert disc in drive A | `drive-a-select-disc` | none (Ctrl+O) | none | none | `file-open` takes discs; no consensus |
| Quick save state | `snapshot-quick-save` | F7 | F7 | F7 | Current key; no consensus |
| Quick load state | no command yet | Shift+F7 | Shift+F7 | Shift+F7 | Pair of F7; MAME loads on Shift+F7 |
| Screenshot | `screenshot-save` | F12 | F12 | Ctrl+F7 | F12: CPCEC, Sugarbox, MAME; web: F12 is the browser's, Ctrl+F7 is WinAPE's |
| Fullscreen | `video-fullscreen-toggle` | Alt+Enter | Ctrl+Cmd+F | Alt+Enter | CPCEC, JavaCPC, Sugarbox, MAME; frees F11 |
| Turbo / max speed | `speed-max-toggle` | F4 | F4 | F4 | No consensus (F6, F9, F10); F4 is freed by Mod+Q and no browser uses it bare |
| Flip disc A | `drive-a-flip-disc` | Shift+F4 | Shift+F4 | Shift+F4 | No consensus; WinAPE's Shift+F1 is a CPC chord, Caprice32's Shift+F5 is a reload on the web |
| Flip disc B | `drive-b-flip-disc` | Ctrl+Shift+F4 | Cmd+Shift+F4 | none (palette) | Pair of Shift+F4 |
| Swap discs A and B | `drives-swap` | none (palette) | none | none | Only WinAPE has a key (Ctrl+Shift+F3) |
| Tape play | `tape-play` | none (palette) | none | none | No consensus (F4, F2, F8) |
| Joystick emulation toggle | no command yet (`joystick-1-simulated` is a radio) | none | none | none | No consensus (F7, Ctrl+F4) |
| Show / hide the menu bar | `ui-menu-toggle` | Shift+F10 | Shift+F10 | Shift+F10 | F1 and F10 (the emulators' menu keys) are taken; Shift+F10 is the host's menu chord |
| Open debugger | `view-disassembly` | Ctrl+Shift+D | Cmd+Shift+D | none (palette) | No consensus; F5 already pauses |
| Command palette | `palette-open` | Ctrl+Shift+P | Cmd+Shift+P | Ctrl+Shift+P, Alt+Shift+P | VS Code, Chrome DevTools; second chord for Firefox |
| Paste as typing | `autotype-paste` | Ctrl+V | Cmd+V | Ctrl+V | Host convention; the emulators' F11 goes to the debugger |
| Quit | `exit` | Ctrl+Q, Alt+F4 (Windows) | Cmd+Q | none (close the tab) | Host convention; the emulators' F10 goes to the debugger |
| Next rendering | `video-rendering-next` | Shift+F9 | Shift+F9 | Shift+F9 | Loses F9 to the debugger; no consensus |
| Overlay | `overlay-toggle` | F6 | F6 | F6 | Unchanged |
| Keyboard mapping | `keyboard-mapping-toggle` | Shift+F12 | Shift+F12 | none (palette) | Loses F12 to the screenshot; F12 is the browser's |
| Multiface stop | `multiface-stop` | Shift+F8 | Shift+F8 | Shift+F8 | Unchanged |

F-row after the change (desktop): F4 speed, F5 run/pause, F6 overlay, F7 quick snapshot,
F8 run/pause, F9 breakpoint, F10 step over, F11 step into, F12 screenshot.

Open points:

- The web chords (Alt+F11, Shift+F10, Ctrl+F7, Ctrl+F8, Ctrl+Shift+F8, Shift+F4, Alt+Shift+P,
  Ctrl+O) are not known to be reserved by a browser but were not tested (unverified); F6 moves
  the focus to the address bar in some browsers (unverified).
- On macOS the F-keys need Fn unless the system is set to use them as standard function keys
  (unverified).
- A chord with Ctrl or Alt must not reach the CPC as CONTROL or COPY (see section 1).
- Commands to add: quick load of the last quick snapshot, a joystick emulation toggle, run to
  the cursor of the disassembly.
