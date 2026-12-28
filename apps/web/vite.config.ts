// SPDX-License-Identifier: Apache-2.0
// The development server, the preview server, the production build and the tests of the setup
// view (spec F13). The forwarder of D-F13-10 is installed in both servers, ahead of Vite's own
// handlers; neither server listens anywhere but the loopback address.

import solid from 'vite-plugin-solid';
import { defineConfig, type Plugin } from 'vitest/config';

import { createForwarder, portFrom } from './dev/forwarder.ts';

/** The built page may load from its own origin and nothing else (D-F13-13). */
const CONTENT_SECURITY_POLICY = [
  "default-src 'none'",
  "script-src 'self'",
  "style-src 'self'",
  "img-src 'self'",
  "connect-src 'self'",
  "base-uri 'none'",
  "form-action 'none'"
].join('; ');

function forwarder(): Plugin {
  const handler = createForwarder({
    stateDir: process.env['FIRE_STATE_DIR'],
    apiPort: portFrom(process.env['FIRE_WEB_API_PORT'], 3473, 'FIRE_WEB_API_PORT')
  });
  return {
    name: 'ever-fire:forwarder',
    configureServer(server) {
      server.middlewares.use(handler);
    },
    configurePreviewServer(server) {
      server.middlewares.use(handler);
    }
  };
}

function contentSecurityPolicy(): Plugin {
  return {
    name: 'ever-fire:content-security-policy',
    apply: 'build',
    transformIndexHtml() {
      return [
        {
          tag: 'meta',
          attrs: { 'http-equiv': 'Content-Security-Policy', content: CONTENT_SECURITY_POLICY },
          injectTo: 'head-prepend'
        }
      ];
    }
  };
}

export default defineConfig(() => {
  const port = portFrom(process.env['FIRE_WEB_PORT'], 5173, 'FIRE_WEB_PORT');
  return {
    plugins: [solid(), forwarder(), contentSecurityPolicy()],
    cacheDir: process.env['FIRE_E2E_VITE_CACHE_DIR'],
    // The `Host` check names the port, so the port is the one asked for or the server does not start.
    server: { host: '127.0.0.1', port, strictPort: true, cors: false },
    preview: { host: '127.0.0.1', port: port + 1, strictPort: true, cors: false },
    // Every file but index.html lands under assets/, the only other path Fire serves without a
    // token, and none becomes a data: address, which the page's content-security policy refuses
    // (spec F13, D-F13-31; spec F12, D-F12-53).
    build: { target: 'es2023', cssCodeSplit: false, sourcemap: false, assetsInlineLimit: 0 },
    test: {
      environment: 'node',
      include: ['src/**/*.test.{ts,tsx}', 'dev/**/*.test.ts', 'scripts/**/*.test.ts'],
      setupFiles: ['src/test/setup.ts'],
      restoreMocks: true,
      // A test waits for the page with `settled` (src/test/wait.ts), whose bound is thirty seconds
      // because the gate's runner is shared. The test's own limit has to be above that, or it is
      // the limit that ends a slow run and the message says nothing about what was waited for.
      testTimeout: 120_000,
      hookTimeout: 120_000
    }
  };
});
