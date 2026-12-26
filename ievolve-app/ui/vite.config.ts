import react from '@vitejs/plugin-react';
import { defineConfig } from 'vitest/config';

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: { host: 'localhost', port: 5183, strictPort: true },
  build: {
    target: 'es2023',
    // The content security policy does not allow data: URLs.
    assetsInlineLimit: 0,
    rolldownOptions: {
      input: ['index.html', 'approval.html', 'tray.html', 'splash.html'],
    },
  },
  test: { environment: 'jsdom', setupFiles: ['./src/test-setup.ts'] },
});
