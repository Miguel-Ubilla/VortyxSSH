import { writable } from 'svelte/store';

// Dashboard organisation prefs: grouping, folded sections, sort, and the order in which
// cards were dragged. Like the sidebar collapse (./ui.ts) they survive restarts: persisted
// canonically through tauri-plugin-store, mirrored to localStorage for first paint and for
// a plain browser (Playwright, vite preview).
const STORAGE_KEY = 'vtx-dashboard-view';
const PREFS_FILE = 'settings.json';
const PREFS_ENTRY = 'dashboardView';

/** The ordering of dashboard cards: the user's own order, by name, or by status. */
export type TileSort = 'custom' | 'name' | 'status';

/** Cards laid out in a grid of columns, or one per row. */
export type TileLayout = 'grid' | 'list';

interface FleetViewState {
  /** Splits the grid into one section per first tag. */
  groupByTag: boolean;
  layout: TileLayout;
  /** Folded sections by tag; '' stands for "Untagged", which no trimmed tag can be. */
  collapsed: string[];
  sort: TileSort;
  /** Hosts in the custom order, as named by `orderKeys`. */
  order: string[];
}

const SORT_CHOICES: readonly TileSort[] = ['custom', 'name', 'status'];

const asStringList = (v: unknown): string[] =>
  Array.isArray(v) ? [...new Set(v.filter((s): s is string => typeof s === 'string'))] : [];

/** Coerces an untrusted persisted value into a valid view, falling back field by field. */
function readView(raw: unknown): FleetViewState {
  const v = (typeof raw === 'object' && raw !== null ? raw : {}) as Record<string, unknown>;
  return {
    groupByTag: typeof v.groupByTag === 'boolean' ? v.groupByTag : false,
    layout: v.layout === 'list' ? 'list' : 'grid',
    collapsed: asStringList(v.collapsed),
    sort: SORT_CHOICES.find((s) => s === v.sort) ?? 'custom',
    order: asStringList(v.order)
  };
}

function readLocalCopy(): FleetViewState {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    return readView(raw ? JSON.parse(raw) : null);
  } catch {
    return readView(null); // localStorage unavailable or corrupt: use the defaults.
  }
}

function writeLocalCopy(view: FleetViewState): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(view));
  } catch {
    // localStorage unavailable (hardened webview): the copy in the store is canonical.
  }
}

async function writePrefsEntry(view: FleetViewState): Promise<void> {
  try {
    const { load } = await import('@tauri-apps/plugin-store');
    const store = await load(PREFS_FILE);
    await store.set(PREFS_ENTRY, view);
    await store.save();
  } catch {
    // Not running under Tauri (tests, vite preview): the localStorage mirror is enough.
  }
}

function createFleetView() {
  const initial = readLocalCopy();
  const { subscribe, set: setStore } = writable<FleetViewState>(initial);
  let current = initial;
  let interacted = false;

  // `user` flags a deliberate change: it writes the canonical store and keeps a late
  // hydrate from reverting it.
  function apply(view: FleetViewState, user: boolean): void {
    current = view;
    setStore(view);
    writeLocalCopy(view);
    if (user) {
      interacted = true;
      void writePrefsEntry(view);
    }
  }

  return {
    subscribe,
    toggleGroupByTag: () => apply({ ...current, groupByTag: !current.groupByTag }, true),
    setLayout: (layout: TileLayout) => apply({ ...current, layout }, true),
    /** Folds or unfolds a section. */
    toggleCollapsed: (key: string) =>
      apply(
        {
          ...current,
          collapsed: current.collapsed.includes(key)
            ? current.collapsed.filter((k) => k !== key)
            : [...current.collapsed, key]
        },
        true
      ),
    setSort: (sort: TileSort) => apply({ ...current, sort }, true),
    /** Stores a custom order, which then becomes what the dashboard shows. */
    setOrder: (order: string[]) => apply({ ...current, sort: 'custom', order }, true),
    /** Reconciles with the canonical tauri-plugin-store value (called by onMount of the layout). */
    async hydrate(): Promise<void> {
      try {
        const { load } = await import('@tauri-apps/plugin-store');
        const store = await load(PREFS_FILE);
        const saved = await store.get<unknown>(PREFS_ENTRY);
        if (!interacted && saved !== undefined) apply(readView(saved), false);
      } catch {
        // Store unreachable: keep the mirrored value.
      }
    }
  };
}

export const fleetView = createFleetView();
