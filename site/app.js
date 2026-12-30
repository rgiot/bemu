// The site's tabs. One emulator at a time: a tab makes its own when it is opened, and it is
// destroyed when another tab is (two would share the keyboard, the sound and the GPU).
import * as full from './tabs/full.js';
import * as light from './tabs/light.js';
import * as validation from './tabs/validation.js';

const TABS = { about: null, full, light, validation };

/** The emulator of the open tab, and the element it draws in. */
let current = null;
/** Bumped by each tab opened and each emulator asked: an emulator made for an older one is dropped. */
let generation = 0;
/** An AudioContext made in the click that opened a tab: the browser lets it play. */
let pendingAudio = null;

/** The `Bemu` class, loaded once. */
let bemuModule = null;
export async function loadBemu() {
  bemuModule ??= import('./pkg/bemu.js');
  return (await bemuModule).Bemu;
}

/**
 * A new emulator in `screen` (the one before destroyed), with `config` (see Bemu.create). Rejects
 * with an AbortError when another tab or emulator was asked while it was being made.
 */
export async function mountEmulator(screen, config, options = {}) {
  unmountEmulator();
  const mine = ++generation;
  const Bemu = await loadBemu();
  const placeholder = screen.querySelector('.placeholder');
  const audioContext = pendingAudio ?? undefined;
  pendingAudio = null;
  let emu;
  try {
    emu = await Bemu.create(screen, config, { audioContext, ...options });
  } catch (error) {
    audioContext?.close();
    if (placeholder) placeholder.textContent = `The emulator could not start: ${error.message ?? error}`;
    throw error;
  }
  if (mine !== generation) {
    // another tab, or another emulator, was asked meanwhile
    emu.destroy();
    for (const canvas of screen.querySelectorAll('canvas')) canvas.remove();
    throw new DOMException('superseded', 'AbortError');
  }
  placeholder?.remove();
  const bar = screen.parentElement.querySelector('.indicators');
  current = { emu, screen, stopIndicators: bar ? indicators(emu, bar) : null };
  window.emu = emu; // for the browser's console
  return emu;
}

/** The emulator of the open tab destroyed, its picture removed. */
export function unmountEmulator() {
  if (!current) return;
  const { emu, screen, stopIndicators } = current;
  current = null;
  stopIndicators?.();
  emu.destroy();
  for (const canvas of screen.querySelectorAll('canvas')) canvas.remove();
  if (window.emu === emu) delete window.emu;
}

/**
 * The LEDs of the drives and the frame rate of `emu` in `bar` (an `.indicators` element under the
 * picture). The LEDs are the machine's (`emu.driveLeds`). Returns what stops them.
 */
function indicators(emu, bar) {
  const leds = ['A', 'B'].map((name) => {
    const drive = document.createElement('span');
    drive.className = 'drive';
    const led = document.createElement('span');
    led.className = 'led';
    drive.append(led, `Drive ${name}`);
    return { drive, led };
  });
  const rate = document.createElement('span');
  rate.className = 'rate';
  const cost = document.createElement('span');
  cost.className = 'cost';
  const mute = document.createElement('span');
  mute.className = 'cost';
  bar.replaceChildren(...leds.map(({ drive }) => drive), rate, cost, mute);
  bar.hidden = false;
  let frame = 0;
  let lastTick = 0;
  let lastStats = 0;
  const tick = (now) => {
    // figures that no longer come are not left there as if they were true (the emulator paused, or
    // this page not shown, sends none)
    if (!emu.running || now - lastTick > 500) lastStats = now;
    lastTick = now;
    if (now - lastStats > 3000) {
      rate.textContent = 'the emulator does not answer';
      cost.textContent = '';
    }
    const silent = emu.running && !emu.audioRunning ? 'no sound yet: tap or click the picture' : '';
    if (mute.textContent !== silent) mute.textContent = silent;
    leds.forEach(({ led }, i) => led.style.setProperty('--lit', emu.driveLeds?.[i] ?? 0));
    frame = requestAnimationFrame(tick);
  };
  frame = requestAnimationFrame(tick);
  // The figures of the last few seconds, averaged: a second's count depends on where the frames
  // fall against the second's ends, and a second catching up on a slow one counts 51 or 52.
  const recent = [];
  // Longer figures may take a line more on a narrow screen: the room once taken is kept, for the
  // page not to move up and down with them.
  let width = 0;
  const keepRoom = () => {
    if (bar.clientWidth !== width) bar.style.minHeight = '';
    width = bar.clientWidth;
    bar.style.minHeight = `${bar.offsetHeight}px`;
  };
  const onStats = ({ fps, speed, performance }) => {
    const { frameMs, drawMs, drawFps, hidden, replaced } = performance;
    lastStats = lastTick;
    recent.push({ fps, drawFps, speed, frameMs, drawMs, hidden, replaced });
    if (recent.length > 4) recent.shift();
    const mean = (key) => recent.reduce((sum, s) => sum + s[key], 0) / recent.length;
    // (the frames emulated, 50 a second at real time, then the pictures really drawn)
    rate.textContent = `${mean('speed').toFixed(2)}× real time (${mean('fps').toFixed(0)} frames/s), ${mean('drawFps').toFixed(0)} shown`;
    // what a frame costs this computer, of the 20 ms it lasts
    // (why a frame emulated is not shown: left without a picture to keep up, or followed by
    // another one before the screen's refresh)
    const lost = [['hidden', 'skipped'], ['replaced', 'replaced']]
      .filter(([key]) => mean(key) >= 0.5)
      .map(([key, name]) => `, ${mean(key).toFixed(0)} ${name}/s`).join('');
    cost.textContent = `emulation ${mean('frameMs').toFixed(1)} ms, drawing ${mean('drawMs').toFixed(1)} ms a frame${lost}`;
    keepRoom();
  };
  emu.on('stats', onStats);
  return () => {
    cancelAnimationFrame(frame);
    emu.off('stats', onStats);
    bar.replaceChildren();
    bar.style.minHeight = '';
    bar.hidden = true;
  };
}

/** The emulator of the open tab, if any. */
export function currentEmulator() {
  return current?.emu ?? null;
}

/** An AudioContext made now, in a click: the next emulator plays its sound at once. */
export function unlockAudio() {
  if (pendingAudio || typeof AudioContext === 'undefined') return;
  try {
    pendingAudio = new AudioContext();
  } catch {
    pendingAudio = null;
  }
}

/** A file saved by the browser. */
export function download(bytes, name, type = 'application/octet-stream') {
  const link = document.createElement('a');
  link.href = URL.createObjectURL(new Blob([bytes], { type }));
  link.download = name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 1000);
}

/** Copy buttons on the code samples. */
for (const pre of document.querySelectorAll('pre')) {
  const button = document.createElement('button');
  button.className = 'copy';
  button.type = 'button';
  button.textContent = 'Copy';
  button.onclick = async () => {
    await navigator.clipboard.writeText(pre.querySelector('code').textContent);
    button.textContent = 'Copied';
    setTimeout(() => { button.textContent = 'Copy'; }, 1500);
  };
  pre.append(button);
}

let openTab = null;

/** Shows a tab, or the tab holding the element of that id (an anchor inside it). */
async function show(hash) {
  let name = hash;
  let anchor = null;
  if (!(name in TABS)) {
    anchor = hash ? document.getElementById(hash) : null;
    name = anchor?.closest('[role="tabpanel"]')?.id ?? 'about';
  }
  if (name === openTab) {
    anchor?.scrollIntoView();
    return;
  }
  const leaving = openTab && TABS[openTab];
  openTab = name;
  for (const tab of document.querySelectorAll('[role="tab"]')) {
    tab.setAttribute('aria-selected', String(tab.getAttribute('aria-controls') === name));
  }
  for (const panel of document.querySelectorAll('[role="tabpanel"]')) panel.hidden = panel.id !== name;
  leaving?.leave?.();
  generation++;
  unmountEmulator();
  if (anchor) anchor.scrollIntoView();
  else window.scrollTo(0, 0);
  try {
    await TABS[name]?.enter?.(document.getElementById(name));
  } catch (error) {
    if (error?.name !== 'AbortError') console.error(error);
  }
}

// a click on a tab (or on a link to one) is the visitor's gesture: the sound may start
document.addEventListener('click', (event) => {
  const link = event.target.closest('a[href^="#"]');
  if (link && link.getAttribute('href').slice(1) in TABS && link.getAttribute('href') !== '#about') unlockAudio();
});
window.addEventListener('hashchange', () => show(location.hash.slice(1)));
show(location.hash.slice(1));
