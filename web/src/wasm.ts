import { utf8dec } from './dom';

export type WasmFn = (...args: (number | bigint)[]) => number;
interface TypeInfo {
  size: number;
  values: Record<string, number>;
  fields: Record<string, { offset: number }>;
  bits: Record<string, { lsb: number; width: number }>;
}

export let ex: Record<string, WasmFn>;
export let mem: WebAssembly.Memory;
let fnTable: WebAssembly.Table;
let T: { types: Record<string, TypeInfo> };
let dvBuf: ArrayBufferLike | undefined;
let dv: DataView;

/** Memory growth detaches the old buffer, so re-wrap whenever it changes. */
export const view = () => (dvBuf !== mem.buffer ? ((dvBuf = mem.buffer), (dv = new DataView(dvBuf))) : dv);
export const bytes = (ptr: number, len: number) => new Uint8Array(mem.buffer, ptr, len);
export const type = (name: string) => T.types[name]!;
export const E = (t: string, name: string) => type(t).values[name]!;
export const F = (t: string, field: string) => type(t).fields[field]!.offset;

export async function loadWasm(url: string) {
  const { instance } = await WebAssembly.instantiateStreaming(fetch(url), {
    env: { log: (p: number, n: number) => console.log('[wasm]', utf8dec.decode(bytes(p, n))) },
  });
  ex = instance.exports as unknown as Record<string, WasmFn>;
  mem = instance.exports.memory as WebAssembly.Memory;
  fnTable = instance.exports.__indirect_function_table as WebAssembly.Table;
  const p = ex.ghostty_type_json!();
  T = JSON.parse(utf8dec.decode(bytes(p, mem.buffer.byteLength - p)).split('\0')[0]!);
}

/** Calls a function pointer handed to us by the library. */
export const callPtr = (idx: number, ...args: number[]) => (fnTable.get(idx) as (...a: number[]) => number)(...args);

export function newOpaque(fn: (slot: number) => number) {
  const slot = ex.ghostty_wasm_alloc_opaque!();
  const rc = fn(slot);
  if (rc !== 0) throw new Error(`${fn} failed: ${rc}`);
  const h = ex.ghostty_wasm_take_opaque!(slot);
  ex.ghostty_wasm_free_opaque!(slot);
  return h;
}

// JS functions can't go into a wasm table directly, so wrap each one in a tiny
// module that imports it with the right signature (all i32 on wasm32).
export function wasmCallback(fn: (...args: number[]) => number | void, nParams: number, hasResult: boolean) {
  const sig = [0x60, nParams, ...Array<number>(nParams).fill(0x7f), hasResult ? 1 : 0, ...(hasResult ? [0x7f] : [])];
  const section = (id: number, body: number[]) => [id, body.length, ...body];
  const mod = new Uint8Array([0, 0x61, 0x73, 0x6d, 1, 0, 0, 0,
    ...section(1, [1, ...sig]),
    ...section(2, [1, 1, 0x65, 1, 0x66, 0, 0]),
    ...section(7, [1, 1, 0x66, 0, 0])]);
  const wrapped = new WebAssembly.Instance(new WebAssembly.Module(mod), { e: { f: fn } }).exports.f;
  const idx = fnTable.grow(1);
  fnTable.set(idx, wrapped);
  return idx;
}
