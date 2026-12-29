import { describe, expect, it } from 'vitest';
import { canGoBack, canGoForward, emptyTrail, step, visit } from '#lib/features/files/paneTrail.ts';

const walk = (...paths: string[]) => paths.reduce(visit, emptyTrail());

describe('paneTrail', () => {
  it('starts with nowhere to go', () => {
    const trail = emptyTrail();
    expect(canGoBack(trail)).toBe(false);
    expect(canGoForward(trail)).toBe(false);
    expect(step(trail, -1)).toBeNull();
  });

  it('the first listing is the starting point, not a step back', () => {
    const trail = walk('/home');
    expect(canGoBack(trail)).toBe(false);
    expect(canGoForward(trail)).toBe(false);
  });

  it('ignores a listing of the folder already shown, and an empty path', () => {
    const trail = walk('/a', '/a', '');
    expect(trail.stops).toEqual(['/a']);
  });

  it('goes back and forward along the visited folders', () => {
    let trail = walk('/a', '/a/b', '/a/b/c');
    const back = step(trail, -1)!;
    expect(back.path).toBe('/a/b');
    trail = back.trail;
    expect(canGoBack(trail)).toBe(true);
    expect(canGoForward(trail)).toBe(true);

    const forward = step(trail, 1)!;
    expect(forward.path).toBe('/a/b/c');
    expect(canGoForward(forward.trail)).toBe(false);
  });

  it('the listing that answers a Back step does not add a stop', () => {
    const back = step(walk('/a', '/b'), -1)!;
    expect(visit(back.trail, back.path)).toBe(back.trail);
  });

  it('going somewhere new after stepping back drops the stops ahead', () => {
    const back = step(walk('/a', '/b', '/c'), -1)!;
    const trail = visit(back.trail, '/d');
    expect(trail.stops).toEqual(['/a', '/b', '/d']);
    expect(canGoForward(trail)).toBe(false);
  });

  it('stops at either end', () => {
    const trail = walk('/a', '/b');
    expect(step(trail, 1)).toBeNull();
    expect(step(step(trail, -1)!.trail, -1)).toBeNull();
  });
});
