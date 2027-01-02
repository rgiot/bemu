// Tab 3: the emulator with its own menu bar, and a lot plugged in.
import { mountEmulator } from '../app.js';

const CONFIG = {
  model: '6128',
  ramKb: 576,
  playcity: true,
  digiblaster: true,
  dmp2000: true,
  display: 'raw',
};

export async function enter(panel) {
  const screen = panel.querySelector('#full-screen');
  const status = panel.querySelector('#full-status');
  const say = (text) => { status.textContent = text; };
  say('');
  const emu = await mountEmulator(screen, CONFIG);
  emu.on('error', (error) => say(`error: ${error.message ?? error}`));
  emu.on('audio-error', (error) => say(`no sound: ${error.message ?? error}`));
  await emu.plugM4();
  emu.start();
  emu.canvas.focus({ preventScroll: true });
  say(`running on ${emu.backend}`);
  dropZone(panel.querySelector('#full-drop'), emu, say);
}

export function leave() {}

/** Files dropped on `zone` go in the emulator by their kind. */
function dropZone(zone, emu, say) {
  zone.ondragover = (event) => { event.preventDefault(); zone.classList.add('over'); };
  zone.ondragleave = () => zone.classList.remove('over');
  zone.ondrop = async (event) => {
    event.preventDefault();
    zone.classList.remove('over');
    try {
      for (const file of event.dataTransfer.files) {
        await insertFile(emu, file, event.shiftKey ? 'B' : 'A');
        say(`${file.name} inserted`);
      }
      emu.start();
      emu.canvas.focus({ preventScroll: true });
    } catch (error) {
      say(error.message ?? String(error));
    }
  };
}

/** A cartridge; of a .cro that holds several of them, the group asked. */
async function insertCartridge(emu, file) {
  const groups = await emu.cartridgeGroups(file);
  if (!groups.length) return emu.insertCartridge(file);
  const answer = prompt(`Which of them?\n${groups.map(({ title }, rank) => `${rank + 1}: ${title}`).join('\n')}`, '1');
  const chosen = answer && groups[Number(answer) - 1];
  if (!chosen) throw new Error('no group chosen');
  return emu.insertCartridge(file, chosen.entry);
}

/** A disc, tape, snapshot or cartridge in the emulator, by its name; a zip holds a disc or a cartridge. */
export async function insertFile(emu, file, drive = 'A') {
  const name = file.name.toLowerCase();
  if (name.endsWith('.sna')) return emu.loadSnapshot(file);
  if (/\.(cdt|tzx|wav|voc)$/.test(name)) return emu.insertTape(file);
  if (name.endsWith('.cpr') || name.endsWith('.xpr') || name.endsWith('.cro')) return insertCartridge(emu, file);
  try {
    return await emu.insertDisc(drive, file);
  } catch (error) {
    // a zip without a disc may hold a cartridge
    if (!name.endsWith('.zip')) throw error;
    return insertCartridge(emu, file);
  }
}
