// SPDX-License-Identifier: Apache-2.0
// The shell's own pages (spec F16, D-F16-22): built by Vite, served by the desktop app from the
// program itself. No development server: the program has none (its `custom-protocol` feature).

import solid from 'vite-plugin-solid';
import { defineConfig } from 'vitest/config';

export default defineConfig({
  plugins: [solid()],
  // Every file but index.html lands under assets/, and none becomes a data: address, which the
  // pages' content-security policy refuses.
  build: { target: 'es2023', cssCodeSplit: false, sourcemap: false, assetsInlineLimit: 0 },
  test: {
    environment: 'node',
    include: ['src/**/*.test.{ts,tsx}']
  }
});
