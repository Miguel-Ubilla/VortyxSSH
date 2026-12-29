// Keyboard and focus behaviour shared by every popover menu (`.menu` / `.menu-item`).

/** Runs `action` after closing the menu that holds the clicked item; the native popover then
 *  gives focus back to whatever had it before the menu opened. */
export function pick(e: MouseEvent, action: () => void): void {
  (e.currentTarget as HTMLElement).closest<HTMLElement>('[popover]')?.hidePopover();
  action();
}

/** Moves focus to the first item as the menu opens. */
export function focusFirstItem(e: Event): void {
  if ((e as ToggleEvent).newState === 'open') {
    (e.currentTarget as HTMLElement).querySelector<HTMLElement>('.menu-item')?.focus();
  }
}

/** ↑/↓ cycle around, Home/End jump to the ends; Tab exits (the popover light-dismisses). */
export function stepMenu(e: KeyboardEvent): void {
  const keys: Record<string, number> = { ArrowDown: 1, ArrowUp: -1, Home: 0, End: -1 };
  if (!(e.key in keys)) return;
  const items = [...(e.currentTarget as HTMLElement).querySelectorAll<HTMLElement>('.menu-item')];
  const at = items.indexOf(document.activeElement as HTMLElement);
  const jump = e.key === 'Home' || e.key === 'End';
  const next = jump ? items.at(keys[e.key]) : items[(at + keys[e.key] + items.length) % items.length];
  e.preventDefault();
  next?.focus();
}

/** Opens a popover menu with its top-left corner at (`x`, `y`), then nudges it back inside the
 *  window so none of its edges is clipped. */
export function showMenuAt(menu: HTMLElement, x: number, y: number): void {
  menu.style.left = `${x}px`;
  menu.style.top = `${y}px`;
  menu.showPopover();
  const box = menu.getBoundingClientRect();
  const margin = 4;
  menu.style.left = `${Math.max(margin, Math.min(x, window.innerWidth - box.width - margin))}px`;
  menu.style.top = `${Math.max(margin, Math.min(y, window.innerHeight - box.height - margin))}px`;
}
