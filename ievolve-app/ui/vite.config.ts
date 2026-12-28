import react from '@vitejs/plugin-react';
import { defineConfig } from 'vitest/config';

export default defineConfig({
  plugins: [react(), {
    name: 'exclude-sample-data',
    apply: 'build',
    generateBundle(_, bundle) {
      for (const asset of Object.values(bundle)) {
        if (asset.type === 'chunk') {
          const sample = Object.keys(asset.modules).find(path =>
            /\/src\/(backend\/(mock\/|windows\.ts)|app\/States\.tsx)/.test(path.replaceAll('\\', '/')));
          if (sample) this.error('Sample module in production output: ' + sample);
        }
        const text = asset.type === 'chunk' ? asset.code : asset.source;
        if (typeof text === 'string' && /shop-core|ievolve-sample-windows|升级 tokio 到新版本/.test(text)) {
          this.error('Sample data in production output: ' + asset.fileName);
        }
      }
    },
  }],
  clearScreen: false,
  server: { host: 'localhost', port: 5183, strictPort: true },
  build: {
    target: 'es2023',
    // The content security policy does not allow data: URLs.
    assetsInlineLimit: 0,
    rolldownOptions: {
      input: ['index.html', 'approval.html', 'tray.html', 'splash.html', 'preview.html'],
    },
  },
  test: { environment: 'jsdom', setupFiles: ['./src/test-setup.ts'] },
});
