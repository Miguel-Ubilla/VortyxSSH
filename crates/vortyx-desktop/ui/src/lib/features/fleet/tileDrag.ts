// Geometry used when dragging a dashboard card inside its run of cards (a grid container
// whose children are the cards). It only touches the DOM, leaving Dashboard.svelte with
// just the state.

type Rect = { left: number; top: number; width: number; height: number };

// Distance beyond the run within which a release is still treated as a drop.
const HIT_MARGIN = 24;
// Height of the band along the scroller's top and bottom edges that scrolls while dragging.
const SCROLL_ZONE = 48;

/** Landing spot of the card at `from` for a pointer at (x, y): its index among the run's
 *  other cards, plus a thin marker in the gap it drops into. Null outside the run, where
 *  releasing cancels. */
export function resolveDropSlot(
  run: HTMLElement,
  from: number,
  x: number,
  y: number
): { to: number; marker: Rect } | null {
  const box = run.getBoundingClientRect();
  if (
    x < box.left - HIT_MARGIN ||
    x > box.right + HIT_MARGIN ||
    y < box.top - HIT_MARGIN ||
    y > box.bottom + HIT_MARGIN
  ) {
    return null;
  }
  // Closest card, checking the pointer's own row first: an empty cell past a short final
  // row then means "last" rather than a position in the row above.
  const rects = [...run.children].map((el) => el.getBoundingClientRect());
  let near = -1;
  let best = [Infinity, Infinity];
  rects.forEach((r, i) => {
    if (i === from) return;
    const dy = Math.max(r.top - y, 0, y - r.bottom);
    const dx = Math.max(r.left - x, 0, x - r.right);
    if (dy < best[0] || (dy === best[0] && dx < best[1])) {
      best = [dy, dx];
      near = i;
    }
  });
  if (near < 0) return null;

  // With a single column the cards stack, so the drop side is above/below rather than left/right.
  const r = rects[near];
  const style = getComputedStyle(run);
  const across = style.gridTemplateColumns.split(' ').length > 1;
  const after = across ? x > r.left + r.width / 2 : y > r.top + r.height / 2;
  const to = (near > from ? near - 1 : near) + (after ? 1 : 0);
  const half = (parseFloat(across ? style.columnGap : style.rowGap) || 0) / 2;
  const marker = across
    ? { left: (after ? r.right + half : r.left - half) - 1, top: r.top, width: 2, height: r.height }
    : { left: r.left, top: (after ? r.bottom + half : r.top - half) - 1, width: r.width, height: 2 };
  return { to, marker };
}

/** Closest scrolling ancestor, which a drag scrolls when near its edges. */
export function nearestScroller(el: HTMLElement): HTMLElement {
  for (let p = el.parentElement; p; p = p.parentElement) {
    if (/auto|scroll/.test(getComputedStyle(p).overflowY)) return p;
  }
  return document.documentElement;
}

// Portion of the scroller visible on screen.
function edgeBand(scroller: HTMLElement): { top: number; bottom: number } {
  return scroller === document.documentElement
    ? { top: 0, bottom: innerHeight }
    : scroller.getBoundingClientRect();
}

/** `y` clamped to the scroller's visible band. A pointer held beyond an edge to
 *  auto-scroll (over the status bar, for instance) still drops onto the nearest visible row. */
export function keepInsideScroller(scroller: HTMLElement, y: number): number {
  const { top, bottom } = edgeBand(scroller);
  return Math.min(Math.max(y, top), bottom);
}

/** Pixels to scroll in this frame for a pointer at `y`: the deeper it is inside the
 *  scroller's top or bottom edge band, the faster, and only while the run still reaches
 *  beyond that edge. The lifted card enlarges the scroll area itself, so without that
 *  limit the scroll would chase it endlessly. */
export function autoScrollDelta(scroller: HTMLElement, run: HTMLElement, y: number): number {
  const { top, bottom } = edgeBand(scroller);
  const box = run.getBoundingClientRect();
  let depth = 0;
  if (y < top + SCROLL_ZONE && box.top < top) depth = y - top - SCROLL_ZONE;
  else if (y > bottom - SCROLL_ZONE && box.bottom > bottom) depth = y - bottom + SCROLL_ZONE;
  return Math.round(Math.max(-SCROLL_ZONE, Math.min(SCROLL_ZONE, depth)) / 3);
}

/** Swallows the click that a browser fires on the start element once a drag ends. */
export function suppressNextClick(): void {
  const stop = (e: MouseEvent): void => {
    e.preventDefault();
    e.stopPropagation();
  };
  window.addEventListener('click', stop, { capture: true, once: true });
  setTimeout(() => window.removeEventListener('click', stop, { capture: true }));
}
