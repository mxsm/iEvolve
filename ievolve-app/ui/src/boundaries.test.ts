import { expect, test } from 'vitest';

const files = import.meta.glob<string>(['./**/*.{ts,tsx}', '!./**/*.test.*'], { query: '?raw', import: 'default', eager: true });

test('only src/platform imports the Tauri API', () => {
  const users = Object.keys(files).filter((path) => files[path]?.includes('@tauri-apps/'));
  expect(users).toEqual(['./platform/shell.ts']);
});
