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
    (e.currentTarget as HTMLElement).querySelector<HTMLElement>('.menu-item:not(:disabled)')?.focus();
  }
}

/** ↑/↓ cycle around, Home/End jump to the ends; Tab exits (the popover light-dismisses). It
 *  acts on the menu that holds the focus, so with a submenu nested inside, the keys move
 *  through the submenu's rows while it is the one in use, and through the parent's otherwise. */
export function stepMenu(e: KeyboardEvent): void {
  const keys: Record<string, number> = { ArrowDown: 1, ArrowUp: -1, Home: 0, End: -1 };
  if (!(e.key in keys)) return;
  const menu = (e.target as HTMLElement).closest('[role="menu"]') ?? (e.currentTarget as HTMLElement);
  const items = [...menu.querySelectorAll<HTMLElement>('.menu-item:not(:disabled)')].filter(
    (item) => item.closest('[role="menu"]') === menu
  );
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

/** Places a popover menu under the button that toggles it, right edges aligned, as it opens
 *  (`beforetoggle`). A popover lives in the top layer, so left alone it sits wherever its place
 *  in the page flow happens to fall — cut off at the window's edge, or not following the
 *  scroll. Anchoring to the right edge keeps it inside without measuring it; near the bottom
 *  it opens upwards instead. The button has to be the menu's previous sibling. */
export function placeUnderTrigger(e: Event): void {
  if ((e as ToggleEvent).newState !== 'open') return;
  const menu = e.currentTarget as HTMLElement;
  const trigger = menu.previousElementSibling;
  if (!trigger) return;
  const at = trigger.getBoundingClientRect();
  const gap = 4;
  const flip = at.bottom > window.innerHeight * 0.6;
  menu.style.left = 'auto';
  menu.style.right = `${Math.max(gap, window.innerWidth - at.right)}px`;
  menu.style.top = flip ? 'auto' : `${at.bottom + gap}px`;
  menu.style.bottom = flip ? `${Math.max(gap, window.innerHeight - at.top + gap)}px` : 'auto';
}

/** Opens `submenu` (a popover nested in the open menu) beside the `item` that owns it: on its
 *  right, its first row level with the item, or on its left when the right side has no room. */
export function showSubmenuBeside(submenu: HTMLElement, item: HTMLElement): void {
  const margin = 4;
  const at = item.getBoundingClientRect();
  // Placed before it is shown, so that it is measured at its natural width.
  submenu.style.left = `${at.right}px`;
  submenu.style.top = `${at.top}px`;
  submenu.showPopover();
  const box = submenu.getBoundingClientRect();
  const x = at.right + box.width > window.innerWidth - margin ? at.left - box.width : at.right;
  const y = Math.min(at.top - 4, window.innerHeight - box.height - margin);
  submenu.style.left = `${Math.max(margin, x)}px`;
  submenu.style.top = `${Math.max(margin, y)}px`;
}
