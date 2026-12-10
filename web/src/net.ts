import { utf8 } from './dom';

let ws: WebSocket | null = null;

export const attached = () => ws !== null;

/** Binary frames are pty input; text frames are reserved for control messages. */
export function send(data: Uint8Array | string | null | undefined) {
  if (!data || ws?.readyState !== WebSocket.OPEN) return;
  ws.send((typeof data === 'string' ? utf8.encode(data) : data) as Uint8Array<ArrayBuffer>);
}

export function resize(cols: number, rows: number, pxw = 0, pxh = 0) {
  if (ws?.readyState === WebSocket.OPEN) ws.send(`${cols} ${rows} ${pxw} ${pxh}`);
}

/** Spawns a shell on the server and streams its output; resolves when the shell or connection ends. */
export function openShell(
  cols: number,
  rows: number,
  pxw: number,
  pxh: number,
  cwd: string | null,
  onData: (d: Uint8Array) => void,
) {
  return new Promise<void>((resolve, reject) => {
    const proto = location.protocol === 'https:' ? 'wss' : 'ws';
    const q = new URLSearchParams({ cols: String(cols), rows: String(rows), pxw: String(pxw), pxh: String(pxh) });
    if (cwd) q.set('cwd', cwd);
    const s = new WebSocket(`${proto}://${location.host}/ws?${q.toString()}`);
    s.binaryType = 'arraybuffer';
    s.onopen = () => { ws = s; };
    s.onmessage = (e) => onData(new Uint8Array(e.data as ArrayBuffer));
    s.onclose = () => {
      const opened = ws !== null;
      ws = null;
      if (!opened) reject(new Error('unreachable'));
      else resolve();
    };
  });
}
