// SPDX-License-Identifier: Apache-2.0
import solid from 'vite-plugin-solid';
import { defineConfig } from 'vitest/config';

export default defineConfig({
  plugins: [solid()],
  build: { target: 'es2023', cssCodeSplit: false, assetsInlineLimit: 0 },
  test: { environment: 'happy-dom', include: ['src/**/*.test.{ts,tsx}'] }
});
