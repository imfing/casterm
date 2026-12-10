import assert from 'node:assert/strict';
import test from 'node:test';
import { sprite } from '../web/src/blocks.ts';

test('ASCII and non-block characters fall back to the font', () => {
  assert.equal(sprite(0x41, '#fff', '#000', 8, 16), null);
  assert.equal(sprite(0x20, '#fff', '#000', 8, 16), null);
  assert.equal(sprite(0x2603, '#fff', '#000', 8, 16), null);
});

test('block elements produce gapless CSS sprites preserving copyable text', () => {
  const full = sprite(0x2588, '#112233', '#000000', 8, 16);
  assert.ok(full && full.includes('background:#112233') && full.includes('\u2588'));

  const lowerHalf = sprite(0x2584, '#fff', '#000', 8, 16);
  assert.ok(lowerHalf && lowerHalf.includes('conic-gradient(') && lowerHalf.includes('\u2584'));

  const shade = sprite(0x2592, '#fff', '#000', 8, 16);
  assert.ok(shade && shade.includes('color-mix(in srgb, #fff 50%, #000)'));

  const eighth = sprite(0x2581, '#fff', '#000', 8, 16);
  assert.ok(eighth && eighth.includes('linear-gradient(to top, #fff 12.5%, #000 12.5%)'));
});

test('box drawing lines and rounded arcs snap to cell edges', () => {
  const h = sprite(0x2500, '#fff', '#000', 8, 16);
  assert.ok(h && h.includes('left:0px') && h.includes('right:0px') && h.includes('\u2500'));

  const v = sprite(0x2502, '#fff', '#000', 8, 16);
  assert.ok(v && v.includes('top:0px') && v.includes('bottom:0px') && v.includes('\u2502'));

  const arc = sprite(0x256d, '#fff', '#000', 8, 16);
  assert.ok(arc && arc.includes('border-top-left-radius:') && arc.includes('\u256d'));
});
