import { expect, test } from 'vitest';
import { browserAddress } from './browserViewport';

test('the sidebar resolves local dev servers without sending a search query', () => {
  expect(browserAddress('5173')).toBe('http://localhost:5173/');
  expect(browserAddress(' localhost:3000/index.html ')).toBe('http://localhost:3000/index.html');
  expect(browserAddress('[::1]:9000')).toBe('http://[::1]:9000/');
  expect(browserAddress('127.0.0.1:8000/notes')).toBe('http://127.0.0.1:8000/notes');
  expect(browserAddress('example.com/path?q=1')).toBe('https://example.com/path?q=1');
  expect(browserAddress('http://example.org:8090')).toBe('http://example.org:8090/');
});

test('the sidebar rejects credentials and non-web destinations', () => {
  for (const value of ['','0','65536','123456','file:///C:/file','edge://settings','data:text/plain,a',
    'javascript:alert(0)','https://user:secret@example.org','C:\\project\\index.html','hello world']) {
    expect(browserAddress(value),value).toBeUndefined();
  }
});
