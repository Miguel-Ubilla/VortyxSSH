import type { Page } from '@playwright/test';

/** Opens the «⋯» menu of a host card and clicks one of its items. */
export async function cardAction(
  page: Page,
  host: string,
  item: 'Edit' | 'Delete' | 'Set up an SSH key for'
): Promise<void> {
  await page.getByRole('button', { name: `More actions for ${host}` }).click();
  await page.getByRole('menuitem', { name: `${item} ${host}` }).click();
}

/** Opens the «⋯» menu of a host card (so its items can be asserted on). */
export async function openCardMenu(page: Page, host: string): Promise<void> {
  await page.getByRole('button', { name: `More actions for ${host}` }).click();
}
