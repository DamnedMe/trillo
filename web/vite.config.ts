import { readFileSync } from 'node:fs';

import { defineConfig } from 'vite';

const version = (JSON.parse(readFileSync(new URL('./package.json', import.meta.url), 'utf8')) as { version: string }).version;

// The web app is served by the Trillo server itself (the Worker's static
// assets), so the page and the API share one origin. While developing,
// `npm run dev` forwards the API to a server running locally.
const localServer = process.env.TRILLO_DEV_SERVER ?? 'http://127.0.0.1:8787';

export default defineConfig({
  // The version the settings show (package.json goes up with every release).
  define: { __TRILLO_VERSION__: JSON.stringify(version) },
  build: {
    target: 'es2022',
    // The engine is one big WebAssembly file by nature.
    chunkSizeWarningLimit: 4096,
  },
  worker: { format: 'es' },
  server: {
    proxy: {
      '/api': { target: localServer, ws: true },
      '/health': { target: localServer },
    },
  },
});
