import { defineConfig } from 'vitest/config';
import path from 'node:path';

// Tests de l'interface seulement (le serveur est en Rust : `cargo test`).
export default defineConfig({
  test: {
    include: ['tests/**/*.test.ts'],
    environment: 'node',
  },
  resolve: {
    alias: { '@': path.resolve(__dirname, 'src') },
  },
});
