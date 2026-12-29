// @vitest-environment jsdom
import { describe, expect, it } from 'vitest';
import { keepInsideScroller, autoScrollDelta } from '#lib/features/fleet/tileDrag.ts';

// An element with a box that extends from `top` to `bottom` on screen.
function at(top: number, bottom: number): HTMLElement {
  const el = document.createElement('div');
  el.getBoundingClientRect = () => new DOMRect(0, top, 100, bottom - top);
  return el;
}

describe('auto-scroll while dragging a card', () => {
  const scroller = at(0, 500);
  const tall = at(-200, 900);

  it('scrolls toward an edge, faster the deeper the pointer sits in it', () => {
    expect(autoScrollDelta(scroller, tall, 250)).toBe(0);
    expect(autoScrollDelta(scroller, tall, 470)).toBeGreaterThan(0);
    expect(autoScrollDelta(scroller, tall, 499)).toBeGreaterThan(autoScrollDelta(scroller, tall, 470));
    expect(autoScrollDelta(scroller, tall, 5)).toBeLessThan(0);
  });

  it('stops once the cards end inside the scroller, whatever the lifted card adds', () => {
    expect(autoScrollDelta(scroller, at(-200, 480), 499)).toBe(0);
    expect(autoScrollDelta(scroller, at(10, 900), 5)).toBe(0);
  });
});

describe('drop point while dragging a card', () => {
  it('keeps a pointer past the scroller edge on its nearest visible row', () => {
    const scroller = at(40, 500);
    expect(keepInsideScroller(scroller, 520)).toBe(500);
    expect(keepInsideScroller(scroller, 10)).toBe(40);
    expect(keepInsideScroller(scroller, 250)).toBe(250);
  });
});
