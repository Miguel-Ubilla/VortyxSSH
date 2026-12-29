// Side-effect-free predicate for the terminal's top-edge fade. The fade
// melts output that has scrolled past beneath the title-bar strip, yet it must never
// affect the live prompt: after `clear` (or Ctrl+L) the cursor ends up at the top of the
// viewport, and fading that row would blur the input line. Hence the fade applies only
// when the buffer has scrolled beyond its first line AND the cursor is below the fade
// band. It lives outside the component so the clear/Ctrl+L invariant can be unit-tested
// without an xterm instance.
// The fade dissolves rows close to the top edge; a cursor inside this band counts as the
// live prompt and has to stay sharp.
const FADE_ROW_COUNT = 2;

/**
 * Tells whether the top-edge fade should be applied, based on an xterm buffer's scroll
 * geometry. `viewportY` is the top visible line; `baseY + cursorY` is the absolute row of the cursor.
 */
export function needsTopFade(viewportY: number, baseY: number, cursorY: number): boolean {
  return viewportY > 0 && baseY + cursorY > viewportY + FADE_ROW_COUNT;
}
