function render(nodes) {
  // The isolated window has no access to the application's preferences.
  const scheme = window.matchMedia('(prefers-color-scheme: light)');
  const applyTheme = () => {
    document.documentElement.dataset.theme = scheme.matches ? 'light' : 'dark';
  };
  applyTheme();
  scheme.addEventListener('change', applyTheme);

  const elements = [document.querySelector('main')];
  const choose = current => {
    elements[0].querySelector('[data-picked]')?.removeAttribute('data-picked');
    current.setAttribute('data-picked', '');
  };
  for (const [index, node] of nodes.entries()) {
    if (index === 0) continue;
    const parent = elements[node.parent];
    if (!node.tag) {
      parent.append(document.createTextNode(node.text));
      continue;
    }
    const element = document.createElement(node.tag);
    element.dataset.index = String(index);
    element.tabIndex = 0;
    parent.append(element);
    elements[index] = element;
  }
  for (const type of ['click', 'keydown']) {
    elements[0].addEventListener(type, e => {
      if (type === 'keydown' && !['Enter', ' '].includes(e.key)) return;
      e.preventDefault();
      const target = e.target.closest('[data-index]');
      if (target) choose(target);
    });
  }
  return true;
}
