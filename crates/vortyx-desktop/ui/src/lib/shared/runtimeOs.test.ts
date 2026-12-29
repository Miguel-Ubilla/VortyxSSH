import { describe, expect, it } from 'vitest';
import { dropCoordinates } from '#lib/shared/runtimeOs.ts';

// The place where an OS drop lands, derived from the position each webview reports
// (tauri-runtime-wry wraps it unscaled): it determines which pane and folder row receive the drop.
describe('dropPoint', () => {
  const reported = { x: 1800, y: 600 };

  it('scales WebView2 physical pixels down on Windows', () => {
    expect(dropCoordinates(reported, 1.5, true, 1.5)).toEqual({ x: 1200, y: 400 });
    expect(dropCoordinates(reported, 1, true, 1)).toEqual(reported);
  });

  it('keeps WKWebView points on a Retina Mac and WebKitGTK ones under GDK_SCALE=2', () => {
    expect(dropCoordinates(reported, 2, false, 2)).toEqual(reported);
  });

  it('scales WebKitGTK logical pixels up when the page renders at 1 in a 2x window', () => {
    expect(dropCoordinates(reported, 2, false, 1)).toEqual({ x: 3600, y: 1200 });
  });

  it('keeps the position while the window scale is unknown', () => {
    expect(dropCoordinates(reported, undefined, false, 2)).toEqual(reported);
    expect(dropCoordinates(reported, null, false, 2)).toEqual(reported);
  });
});
