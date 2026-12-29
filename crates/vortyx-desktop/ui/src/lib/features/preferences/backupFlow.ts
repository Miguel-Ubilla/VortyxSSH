import type { BackupPreviewPayload } from '#lib/backend/contract.ts';
import type { MessageKey } from '#lib/shared/lang/catalog.ts';

/** Shortest password the engine accepts when sealing a backup. */
export const MIN_PASSWORD_CHARS = 8;

export type ExportRequest =
  { ok: true; password: string | null } | { ok: false; error: 'short' | 'mismatch' };

/** Validates the export form. Without protection no password is sent. Characters are
 *  counted the way the engine does (code points), not UTF-16 units. */
export function exportRequest(protect: boolean, password: string, confirm: string): ExportRequest {
  if (!protect) return { ok: true, password: null };
  if ([...password].length < MIN_PASSWORD_CHARS) return { ok: false, error: 'short' };
  if (password !== confirm) return { ok: false, error: 'mismatch' };
  return { ok: true, password };
}

/** The warning that goes with a file's version, if any. A newer layout is always a
 *  newer version, even when its version string could not be read. */
export function compatNotice(preview: Pick<BackupPreviewPayload, 'compat' | 'state'>): MessageKey | null {
  if (preview.state === 'tooNew') return 'backup.tooNew';
  switch (preview.compat) {
    case 'newer':
      return 'backup.compatNewer';
    case 'older':
      return 'backup.compatOlder';
    case 'unknown':
      return 'backup.compatUnknown';
    default:
      return null;
  }
}

/** Whether the file cannot be imported at all: its layout is newer than this build can read.
 *  A file from a newer version that still reads is only warned about — what this version
 *  does not know is left out of the import. */
export function importBlocked(preview: Pick<BackupPreviewPayload, 'state'>): boolean {
  return preview.state === 'tooNew';
}

const SECTION_KEYS: Record<string, MessageKey> = {
  hosts: 'backup.section.hosts',
  snippets: 'backup.section.snippets',
  update: 'backup.section.update',
  ui: 'backup.section.ui'
};

/** Message keys for the sections a file lacks; unknown names are skipped. */
export function missingSections(missing: string[]): MessageKey[] {
  return missing.flatMap((name) => (SECTION_KEYS[name] ? [SECTION_KEYS[name]] : []));
}
