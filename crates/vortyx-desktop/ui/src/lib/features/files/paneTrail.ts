// Back/forward trail of one pane: the folders it has shown, in order, and which one is on
// screen. Pure functions over an immutable value, so the component only stores the result.

export type PaneTrail = { stops: string[]; at: number };

export const emptyTrail = (): PaneTrail => ({ stops: [], at: -1 });

/** The pane now shows `path`. Revisiting the current stop changes nothing; arriving anywhere
 *  else discards the stops that were ahead, as a browser does. */
export function visit(trail: PaneTrail, path: string): PaneTrail {
  if (!path || trail.stops[trail.at] === path) return trail;
  const stops = [...trail.stops.slice(0, trail.at + 1), path];
  return { stops, at: stops.length - 1 };
}

export const canGoBack = (trail: PaneTrail): boolean => trail.at > 0;
export const canGoForward = (trail: PaneTrail): boolean => trail.at < trail.stops.length - 1;

/** The trail moved one stop in `direction`, with the folder to list; null at either end. */
export function step(trail: PaneTrail, direction: -1 | 1): { trail: PaneTrail; path: string } | null {
  const at = trail.at + direction;
  if (at < 0 || at >= trail.stops.length) return null;
  return { trail: { ...trail, at }, path: trail.stops[at] };
}
