// Platform hosting the webview, derived from its user agent: WKWebView reports Macintosh,
// WebView2 reports Windows NT, WebKitGTK reports X11; Linux. app.html applies the same macOS
// check for the title-bar inset, and the e2e suite fakes a platform through the user agent only.
export const onMacOS = /Mac/.test(navigator.userAgent);
export const onWindows = /Windows/.test(navigator.userAgent);

/** Position of an OS drag-and-drop, expressed in CSS pixels. Tauri forwards whatever the
 *  webview reports: WebView2 uses physical pixels, whereas WKWebView and WebKitGTK use the
 *  window's logical pixels, each one spanning `scale` (the window's scale factor) physical
 *  pixels. These equal CSS pixels while the page renders at the window's scale; WebKitGTK
 *  with GDK_SCALE=2 and GDK_DPI_SCALE=0.5 renders it at 1 instead. */
export function dropCoordinates(
  position: { x: number; y: number },
  scale?: number | null,
  windows = onWindows,
  ratio = globalThis.devicePixelRatio || 1
): { x: number; y: number } {
  const k = windows ? 1 / ratio : (scale ?? ratio) / ratio;
  return { x: position.x * k, y: position.y * k };
}
