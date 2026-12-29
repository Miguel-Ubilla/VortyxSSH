// Launches a URL in the user's default browser through tauri-plugin-opener. The import
// is dynamic so Vitest / `vite preview` (which have no Tauri runtime) don't break at
// load time, following the same native-call pattern as the theme store. On failure it
// rejects, letting the caller report it through the status bar.
export async function openInBrowser(url: string): Promise<void> {
  const { openUrl } = await import('@tauri-apps/plugin-opener');
  await openUrl(url);
}
