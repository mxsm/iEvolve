// Give existing component tests a deterministic system language without
// preselecting an explicit preference or affecting the Node environment.
if (typeof window !== 'undefined') {
  Object.defineProperty(window.navigator, 'language', { configurable: true, get: () => 'zh-CN' });
}
