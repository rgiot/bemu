// Tab 3: no menu bar and no card; the page's own controls drive the emulator.
import { mountEmulator, download } from '../app.js';
import { insertFile } from './full.js';

export async function enter(panel) {
  const form = panel.querySelector('#light-controls');
  const status = panel.querySelector('#light-status');
  const say = (text) => { status.textContent = text; };
  say('');
  const value = (name) => form.elements[name].value;
  // the CRTC as the select says it: 0, '1A', '1B', 2, 3 or 4
  const crtc = () => (/^\d$/.test(value('crtc')) ? Number(value('crtc')) : value('crtc'));
  // (the precision is not part of the machine, but a new machine is given it again)
  const machine = () => ({ model: value('model'), crtc: crtc(), precision: value('precision') });

  const emu = await mountEmulator(panel.querySelector('#light-screen'), {
    ...machine(),
    display: value('display'),
    keyboard: value('keyboard'),
    menu: false,
  });
  emu.setVolume(Number(value('volume')));
  emu.setMuted(form.elements.mute.checked);
  emu.on('error', (error) => say(`error: ${error.message ?? error}`));
  emu.on('audio-error', (error) => say(`no sound: ${error.message ?? error}`));
  emu.start();

  // what the buttons do: each is one call of the API
  const actions = {
    apply: async () => {
      await emu.configure(machine());
      emu.start();
    },
    start: () => emu.start(),
    pause: () => emu.pause(),
    step: () => emu.stepFrame(),
    reset: () => emu.reset(),
    eject: () => emu.eject('A'),
    type: () => emu.typeText(`${value('text')}\n`),
    fullscreen: () => emu.fullscreen(),
    screenshot: async () => {
      const png = await emu.screenshot();
      if (png) download(png, 'bemu.png', 'image/png');
    },
  };
  form.onclick = async (event) => {
    const action = event.target.closest('button')?.dataset.action;
    if (!action) return;
    try {
      await actions[action]();
      if (action !== 'fullscreen') emu.canvas.focus({ preventScroll: true });
    } catch (error) {
      say(error.message ?? String(error));
    }
  };
  form.elements.text.onkeydown = (event) => {
    if (event.key === 'Enter') {
      event.preventDefault();
      actions.type();
      emu.canvas.focus({ preventScroll: true });
    }
  };
  // a CPC+'s CRTC is its ASIC (3), and only a CPC+ has one
  const isPlus = () => /plus|gx4000/.test(value('model'));
  form.elements.model.onchange = () => {
    if (isPlus()) form.elements.crtc.value = '3';
    else if (value('crtc') === '3') form.elements.crtc.value = '1A';
    form.elements.crtc.disabled = isPlus();
  };
  form.elements.model.onchange();
  form.elements.speed.onchange =() => emu.setSpeed(value('speed'));
  // 16 MHz, 4 MHz or auto, the machine running on
  form.elements.precision.onchange = () => emu.setPrecision(value('precision'));
  form.elements.display.onchange = () => emu.setDisplay(value('display'));
  form.elements.keyboard.onchange = () => emu.setKeyboard(value('keyboard'));
  form.elements.volume.oninput = () => emu.setVolume(Number(value('volume')));
  form.elements.mute.onchange = () => emu.setMuted(form.elements.mute.checked);
  form.elements.file.onchange = async () => {
    const file = form.elements.file.files[0];
    if (!file) return;
    try {
      // a cartridge needs a CPC+: the model follows
      if (/\.[cx]pr$/i.test(file.name) && !/plus|gx4000/.test(value('model'))) {
        form.elements.model.value = '6128plus';
        form.elements.model.onchange();
        await emu.configure(machine());
      }
      await insertFile(emu, file);
      say(`${file.name} inserted${/\.dsk$|\.zip$/i.test(file.name) ? ': type cat, then run"name' : ''}`);
      emu.start();
      emu.canvas.focus({ preventScroll: true });
    } catch (error) {
      say(error.message ?? String(error));
    }
    form.elements.file.value = '';
  };
}

export function leave() {}
