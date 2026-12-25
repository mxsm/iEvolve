import { expect, test } from 'vitest';

const files = import.meta.glob<string>(['./**/*.{ts,tsx}', '!./**/*.test.*'], { query: '?raw', import: 'default', eager: true });

test('only src/platform imports the Tauri API', () => {
  const users = Object.keys(files).filter((path) => files[path]?.includes('@tauri-apps/'));
  expect(users).toEqual(['./platform/shell.ts']);
});

test('pages cannot import the sample implementation, including dynamic imports', () => {
  const violations = Object.entries(files).filter(([file, code]) =>
    file.startsWith('./pages/') && /backend[/\\]+mock\b/.test(code),
  );
  expect(violations.map(([file]) => file)).toEqual([]);
});
