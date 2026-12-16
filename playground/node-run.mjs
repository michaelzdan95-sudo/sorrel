// Run a Sorrel program with the WebAssembly build, the same way the playground does:
//   node playground/node-run.mjs file.sor [check]
import { readFileSync } from "node:fs";
const wasm = readFileSync(new URL("../target/wasm32-unknown-unknown/release/sorrel.wasm", import.meta.url));
const code = readFileSync(process.argv[2], "utf8");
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
const bytes = new TextEncoder().encode(code);
const ptr = inst.exports.sorrel_alloc(bytes.length);
new Uint8Array(inst.exports.memory.buffer, ptr, bytes.length).set(bytes);
process.exitCode = inst.exports.sorrel_run(ptr, bytes.length, { check: 1, test: 2 }[process.argv[3]] ?? 0);
