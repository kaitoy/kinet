import path from 'node:path';
import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig } from 'vitest/config';

const nodeMajor = Number(process.versions.node.split('.')[0]);
// Node 25+ exposes a native experimental `localStorage` getter that evaluates
// to `undefined` without `--localstorage-file` and shadows jsdom's storage.
const nodeTestExecArgv = nodeMajor >= 25 ? ['--no-webstorage'] : [];

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: {
      '@': path.resolve(__dirname, './src'),
    },
  },
  optimizeDeps: {
    exclude: ['@powersync/web', '@journeyapps/wa-sqlite'],
  },
  worker: {
    format: 'es',
  },
  server: {
    port: 5173,
    proxy: {
      '/api-doc': {
        target: 'http://localhost:8080',
        changeOrigin: true,
      },
      '/openapi.json': {
        target: 'http://localhost:8080',
        changeOrigin: true,
      },
      // Keeps the original Host header, which names the tenant on a subdomain.
      '/api': {
        target: 'http://localhost:8080',
      },
      '/.well-known': {
        target: 'http://localhost:8080',
        changeOrigin: true,
      },
      '/mcp': {
        target: 'http://localhost:8080',
      },
      '/oauth/token': {
        target: 'http://localhost:8080',
      },
      '/powersync': {
        target: 'http://localhost:8081',
        changeOrigin: true,
        ws: true,
        rewrite: (path) => path.replace(/^\/powersync/, ''),
      },
    },
  },
  test: {
    environment: 'jsdom',
    setupFiles: ['./src/test-setup.ts'],
    // The larger UI tests take seconds when all files run at once; the default of 5 s is too tight.
    testTimeout: 30_000,
    poolOptions: {
      forks: {
        execArgv: nodeTestExecArgv,
      },
      threads: {
        execArgv: nodeTestExecArgv,
      },
    },
  },
});
