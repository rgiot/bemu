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
  current = { emu, screen };
  window.emu = emu; // for the browser's console
  return emu;
}

/** The emulator of the open tab destroyed, its picture removed. */
export function unmountEmulator() {
  if (!current) return;
  const { emu, screen } = current;
  current = null;
  emu.destroy();
  for (const canvas of screen.querySelectorAll('canvas')) canvas.remove();
  if (window.emu === emu) delete window.emu;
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

async function show(name) {
  if (!(name in TABS)) name = 'about';
  if (name === openTab) return;
  const leaving = openTab && TABS[openTab];
  openTab = name;
  for (const tab of document.querySelectorAll('[role="tab"]')) {
    tab.setAttribute('aria-selected', String(tab.getAttribute('aria-controls') === name));
  }
  for (const panel of document.querySelectorAll('[role="tabpanel"]')) panel.hidden = panel.id !== name;
  leaving?.leave?.();
  generation++;
  unmountEmulator();
  window.scrollTo(0, 0);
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
