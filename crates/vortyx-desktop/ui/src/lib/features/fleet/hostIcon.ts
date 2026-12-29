// Turns the picture a user picks for a host into the small PNG data URI that is stored in
// `hosts.toml`. The scaling is done here, in the webview, so that the backend only has to
// check what it receives: no image decoder is needed on the Rust side.

/** What the picker accepts. */
export const ICON_ACCEPT = 'image/png,image/jpeg,.png,.jpg,.jpeg';

/** Longest side of the stored picture, in pixels: twice the card's 64px tile, so it stays sharp on HiDPI. */
export const ICON_SIZE = 128;

/** Largest file that is read at all; a photo this big would only slow the decoding. */
export const ICON_MAX_FILE_BYTES = 10 * 1024 * 1024;

const TYPES = new Set(['image/png', 'image/jpeg']);
const EXTENSIONS = /\.(png|jpe?g)$/i;

/** Whether `file` is a PNG or JPEG — judged by its type, or by its extension when the type is empty. */
export function isSupportedImage(file: Pick<File, 'name' | 'type'>): boolean {
  return TYPES.has(file.type) || (file.type === '' && EXTENSIONS.test(file.name));
}

/** The size of a `width`×`height` picture once scaled to fit `max` on its longest side,
 *  with the proportions kept. A picture already smaller is not enlarged. */
export function fitWithin(width: number, height: number, max: number): { width: number; height: number } {
  const scale = Math.min(1, max / Math.max(width, height));
  return { width: Math.max(1, Math.round(width * scale)), height: Math.max(1, Math.round(height * scale)) };
}

/** Reads a PNG/JPEG file as a PNG data URI whose longest side is at most `ICON_SIZE`. Rejects with a
 *  message that is fit to display. */
export async function readIcon(file: File): Promise<string> {
  if (!isSupportedImage(file)) throw new Error('Choose a PNG or JPG image.');
  if (file.size > ICON_MAX_FILE_BYTES) throw new Error('That image is too large (10 MB at most).');

  let bitmap: ImageBitmap;
  try {
    bitmap = await createImageBitmap(file);
  } catch {
    throw new Error('That file could not be read as an image.');
  }
  try {
    const { width, height } = fitWithin(bitmap.width, bitmap.height, ICON_SIZE);
    const canvas = document.createElement('canvas');
    canvas.width = width;
    canvas.height = height;
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error('That image could not be processed.');
    ctx.imageSmoothingQuality = 'high';
    ctx.drawImage(bitmap, 0, 0, width, height);
    const uri = canvas.toDataURL('image/png');
    if (!uri.startsWith('data:image/png;base64,')) throw new Error('That image could not be processed.');
    return uri;
  } finally {
    bitmap.close();
  }
}
