import { utf8 } from './dom';

let ws: WebSocket | null = null;

export const attached = () => ws !== null;

export interface ShellOptions {
  cols: number;
  rows: number;
  pxw: number;
  pxh: number;
  cwd?: string | null;
  sessionId?: string | null;
  after?: number;
  onOpen?(): void;
  onData(data: Uint8Array): void;
  onControl?(msg: string): void;
}

export interface ShellClose {
  opened: boolean;
  code: number;
  reason: string;
}

/** Binary frames are pty input; text frames are reserved for control messages. */
export function send(data: Uint8Array | string | null | undefined) {
  if (!data || ws?.readyState !== WebSocket.OPEN) return;
  ws.send((typeof data === 'string' ? utf8.encode(data) : data) as Uint8Array<ArrayBuffer>);
}

export function resize(cols: number, rows: number, pxw = 0, pxh = 0) {
  if (ws?.readyState === WebSocket.OPEN) ws.send(`${cols} ${rows} ${pxw} ${pxh}`);
}

/** Spawns or attaches to a shell on the server and streams its output until the socket closes. */
export function openShell(opts: ShellOptions): Promise<ShellClose> {
  return new Promise((resolve) => {
    const proto = location.protocol === 'https:' ? 'wss' : 'ws';
    const q = new URLSearchParams({
      cols: String(opts.cols),
      rows: String(opts.rows),
      pxw: String(opts.pxw),
      pxh: String(opts.pxh),
    });
    if (opts.cwd) q.set('cwd', opts.cwd);
    if (opts.sessionId) {
      q.set('s', opts.sessionId);
      if (opts.after) q.set('after', String(opts.after));
    }
    const s = new WebSocket(`${proto}://${location.host}/ws?${q.toString()}`);
    s.binaryType = 'arraybuffer';
    let opened = false;
    s.onopen = () => {
      opened = true;
      ws = s;
      opts.onOpen?.();
    };
    s.onmessage = (e) => {
      if (typeof e.data === 'string') opts.onControl?.(e.data);
      else opts.onData(new Uint8Array(e.data as ArrayBuffer));
    };
    s.onclose = (e) => {
      if (ws === s) ws = null;
      resolve({ opened, code: e.code, reason: e.reason });
    };
  });
}
