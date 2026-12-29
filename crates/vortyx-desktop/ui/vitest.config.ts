import { defineConfig } from 'vitest/config';

// Tests unitarios de stores y router: no requieren el plugin de SvelteKit ni el runtime de Tauri.
// Los subpath imports declarados en package.json permiten resolver `#lib/*`.
export default defineConfig({
  test: {
    environment: 'node',
    include: ['src/**/*.test.ts']
  }
});
