// Run a Sorrel program with the WebAssembly build, the same way the playground does:
//   node playground/node-run.mjs main.sor [other.sor ...] [check|test]
// The first file is run; the others can be loaded with `use`, as in the playground.
import { readFileSync } from "node:fs";
import { basename } from "node:path";
const wasm = readFileSync(new URL("../target/wasm32-unknown-unknown/release/sorrel.wasm", import.meta.url));
const args = process.argv.slice(2);
const mode = { check: 1, test: 2 }[args[args.length - 1]];
const files = mode === undefined ? args : args.slice(0, -1);
let inst;
const dec = new TextDecoder();
const { instance } = await WebAssembly.instantiate(wasm, {
  env: {
    sorrel_emit: (s, p, l) => (s ? process.stderr : process.stdout).write(dec.decode(new Uint8Array(inst.exports.memory.buffer, p, l))),
    sorrel_now: () => Date.now() / 1000,
    sorrel_entropy: () => Math.random(),
  },
});
inst = instance;
const joined = files.map(f => basename(f) + "\0" + readFileSync(f, "utf8")).join("\0");
const bytes = new TextEncoder().encode(joined);
const ptr = inst.exports.sorrel_alloc(bytes.length);
new Uint8Array(inst.exports.memory.buffer, ptr, bytes.length).set(bytes);
process.exitCode = inst.exports.sorrel_run_files(ptr, bytes.length, mode ?? 0);
