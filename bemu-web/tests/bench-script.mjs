// Emulation speed in wasm, in node, of a CSL script as the site's validation tab plays it, then of
// its machine once the script is stopped. Not a test: it prints the speeds. The build is
// bench-cartridge.mjs's.
//
//   node tests/bench-script.mjs /tmp/bench script.csl file.dsk [seconds] [skip] [precision]
import { createRequire } from 'node:module';
import { readFileSync } from 'node:fs';
import { basename } from 'node:path';

const [dir, script, file, seconds = '10', skip = '30', precision = 'auto'] = process.argv.slice(2);
if (!dir || !script || !file) {
    console.error('usage: node bench-script.mjs <wasm-bindgen nodejs dir> <script.csl> <file> [seconds] [skip] [precision]');
    process.exit(2);
}
const { ScriptBench } = createRequire(import.meta.url)(`${dir}/b.js`);
const text = readFileSync(script, 'utf8');
const bench = new ScriptBench(text, basename(file), new Uint8Array(readFileSync(file)), precision);
bench.play(Number(skip), 1);
for (const [what, times, shownIn] of [['script', 2, 1], ['script, one picture in 2', 2, 2], ['script, one picture in 4', 2, 4], ['free', 2, 1]]) {
    if (what === 'free') bench.free();
    for (let time = 0; time < times; time++) {
        const start = process.hrtime.bigint();
        const frames = bench.play(Number(seconds), shownIn);
        const wall = Number(process.hrtime.bigint() - start) / 1e9;
        console.log(`${what}: ${(Number(seconds) / wall).toFixed(2)}x real time, ${frames} frames`);
    }
}
