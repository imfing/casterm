// Block elements and box drawing are drawn with CSS instead of font glyphs,
// like Ghostty's sprite font, to avoid antialiased seams between adjacent cells.
// Whatever touches a neighbour is a cell edge (full-cell gradients or 0 offsets),
// which the browser snaps consistently.

const isBlock = (cp: number) => cp >= 0x2580 && cp <= 0x259f;
const isBox = (cp: number) => cp >= 0x2500 && cp <= 0x257f;

// Quadrant bits: UL=1, UR=2, LL=4, LR=8.
const QUADS: Record<number, number> = {
  0x2580: 3, 0x2584: 12, 0x2588: 15, 0x258c: 5, 0x2590: 10,
  0x2596: 4, 0x2597: 8, 0x2598: 1, 0x2599: 13, 0x259a: 9, 0x259b: 7, 0x259c: 11, 0x259d: 2, 0x259e: 6, 0x259f: 14,
};
const SHADES: Record<number, number> = { 0x2591: 25, 0x2592: 50, 0x2593: 75 };

function blockBackground(cp: number, fg: string, bg: string) {
  const shade = SHADES[cp];
  if (shade) return `color-mix(in srgb, ${fg} ${shade}%, ${bg})`;
  const q = QUADS[cp];
  if (q === 15) return fg;
  if (q !== undefined) {
    const c = (bit: number) => (q & bit ? fg : bg);
    // Conic gradients start at 12 o'clock and run clockwise: UR, LR, LL, UL.
    return `conic-gradient(${c(2)} 0 25%, ${c(8)} 0 50%, ${c(4)} 0 75%, ${c(1)} 0)`;
  }
  const edge = (dir: string, pct: number) => `linear-gradient(to ${dir}, ${fg} ${pct}%, ${bg} ${pct}%)`;
  if (cp <= 0x2587) return edge('top', ((cp - 0x2580) / 8) * 100); // lower n/8
  if (cp <= 0x258f) return edge('right', ((0x2590 - cp) / 8) * 100); // left n/8
  if (cp === 0x2594) return edge('bottom', 12.5);
  if (cp === 0x2595) return edge('left', 12.5);
  return null;
}

// [up, right, down, left] per codepoint from U+2500: 0 none, 1 light, 2 heavy, '.' left to the font.
const ARMS = '0101020210102020................................0110021001200220001100120021002211001200210022001001100220012002111012102110112021202210122022201011101220111021202120121022202201110112021102120121012202210222110111021201120221012102220122021111111212111212211111212121211222111122122122121222212222212222................................................................................................................................................................000110000100001000022000020000200201102001022010';
const ARCS: Record<number, [number, number]> = { 0x256d: [1, 1], 0x256e: [-1, 1], 0x256f: [-1, -1], 0x2570: [1, -1] };

const px = (n: number) => `${+n.toFixed(3)}px`;

/** Absolutely positioned pieces; sides given as 0 snap to the cell edge exactly like neighbouring cells. */
type Box = { l?: number; t?: number; r?: number; b?: number; w?: number; h?: number; css?: string };
const piece = ({ l, t, r, b, w, h, css = '' }: Box) => {
  const sides = Object.entries({ left: l, top: t, right: r, bottom: b, width: w, height: h })
    .filter(([, v]) => v !== undefined).map(([k, v]) => `${k}:${px(v!)}`).join(';');
  return `<i style="${sides};${css}"></i>`;
};

function boxPieces(cp: number, fg: string, cw: number, ch: number) {
  const lt = Math.max(1, Math.round(ch / 16));
  const cx = cw / 2, cy = ch / 2;
  const fill = `background:${fg}`;
  const arc = ARCS[cp];
  if (arc) {
    // One element with two borders and a rounded corner; the borders run out to the cell edges.
    const [dx, dy] = arc, h = lt / 2;
    const near = { x: cx - h, y: cy - h }, far = { x: cw - cx - h, y: ch - cy - h };
    const bx = dx > 0 ? 'left' : 'right', by = dy > 0 ? 'top' : 'bottom';
    const r = Math.min(cx, cy) + h;
    return piece({
      l: dx > 0 ? near.x : 0, r: dx > 0 ? 0 : far.x,
      t: dy > 0 ? near.y : 0, b: dy > 0 ? 0 : far.y,
      css: `border-${by}:${px(lt)} solid ${fg};border-${bx}:${px(lt)} solid ${fg};border-${by}-${bx}-radius:${px(r)}`,
    });
  }
  const a = ARMS.slice((cp - 0x2500) * 4, (cp - 0x2500) * 4 + 4);
  if (a[0] === '.') return null;
  const [up, right, down, left] = [...a].map((d) => +d * lt) as [number, number, number, number];
  const ext = Math.max(up, right, down, left) / 2; // overlap at the centre so joints are filled
  let out = '';
  if (up && up === down) out += piece({ l: cx - up / 2, w: up, t: 0, b: 0, css: fill });
  else {
    if (up) out += piece({ l: cx - up / 2, w: up, t: 0, h: cy + ext, css: fill });
    if (down) out += piece({ l: cx - down / 2, w: down, t: cy - ext, b: 0, css: fill });
  }
  if (left && left === right) out += piece({ t: cy - left / 2, h: left, l: 0, r: 0, css: fill });
  else {
    if (left) out += piece({ t: cy - left / 2, h: left, l: 0, w: cx + ext, css: fill });
    if (right) out += piece({ t: cy - right / 2, h: right, l: cx - ext, r: 0, css: fill });
  }
  return out;
}

/**
 * Span markup that draws `cp` itself, or null to fall back to the font. The character stays
 * in the DOM (transparent) so copying text still works.
 */
export function sprite(cp: number, fg: string, bg: string, cw: number, ch: number) {
  if (isBlock(cp)) {
    const background = blockBackground(cp, fg, bg);
    return background && `<span class="c" style="color:transparent;background:${background}">${String.fromCodePoint(cp)}</span>`;
  }
  if (isBox(cp)) {
    const pieces = boxPieces(cp, fg, cw, ch);
    return pieces && `<span class="c x" style="color:transparent;background:${bg}">${String.fromCodePoint(cp)}${pieces}</span>`;
  }
  return null;
}
