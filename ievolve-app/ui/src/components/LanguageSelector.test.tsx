import { act, cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import States from '../app/States';
import { BackendContext } from '../backend/context';
import { SampleBackend } from '../backend/mock/sample';
import { setLanguage } from '../i18n';
import { Settings } from '../pages/settings/Settings';
import { LanguageSelector } from './LanguageSelector';
import { CheckBars, Mark } from './ui';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  setLanguage('system');
});

test('the display language is first in General and keyboard selection preserves focus and demo state', async () => {
  const user = userEvent.setup();
  setLanguage('zh-CN');
  render(<BackendContext value={new SampleBackend()}><Settings tab="general"/></BackendContext>);
  await screen.findByRole('radiogroup', { name: '界面语言' });
  const chinese = screen.getByRole('radio', { name: '简体中文', checked: true });
  const english = screen.getByRole('radio', { name: 'English' });
  await user.tab();
  expect(document.activeElement).toBe(chinese);
  await user.tab();
  expect(document.activeElement).toBe(screen.getByRole('combobox', { name: '发送快捷键' }));
  await user.tab();
  expect(document.activeElement).toBe(screen.getByRole('combobox', { name: '任务运行时' }));
  await user.tab();
  expect(document.activeElement).toBe(screen.getByRole('link', { name: /默认模型/ }));
  await user.tab();
  const hints = screen.getByRole('switch', { name: '显示快捷键提示' });
  expect(document.activeElement).toBe(hints);
  await user.keyboard(' ');
  const state = hints.getAttribute('aria-checked');
  for (let i = 0; i < 4; i++) await user.tab({ shift: true });
  await user.keyboard('{ArrowRight}');
  expect(document.activeElement).toBe(english);
  expect(screen.getByRole('radio', { name: 'English', checked: true })).toBe(english);
  expect(screen.getByRole('radiogroup', { name: 'Display language' })).toBeTruthy();
  expect(screen.getByRole('heading', { name: 'General' })).toBeTruthy();
  expect(screen.getByRole('link', { name: 'View workspace setup' }).getAttribute('href')).toBe('#/setup');
  expect(screen.getByRole('switch', { name: 'Show keyboard shortcuts' })).toBe(hints);
  expect(hints.getAttribute('aria-checked')).toBe(state);
  expect(screen.getByRole('status').textContent).toContain('Show keyboard shortcuts');
  expect(localStorage.getItem('language')).toBe('en');
  await user.keyboard('{ArrowLeft}');
  expect(document.activeElement).toBe(chinese);
  expect(screen.getByRole('status').textContent).toContain('显示快捷键提示');
  expect(localStorage.getItem('language')).toBe('zh-CN');
});

test('system mode identifies the effective language and keeps native names and accessible labels current', async () => {
  const user = userEvent.setup();
  const system = vi.spyOn(navigator, 'language', 'get').mockReturnValue('en-GB');
  setLanguage('system');
  render(<>
    <LanguageSelector/>
    <Mark kind="ask" label/>
    <CheckBars passed={1} running={0} total={1}/>
    <CheckBars passed={2} running={1} total={4}/>
  </>);
  const radio = screen.getByRole('radio', { name: 'System', checked: true });
  const chinese = screen.getByRole('radio', { name: '简体中文' });
  const english = screen.getByRole('radio', { name: 'English' });
  expect(screen.getByText('Current language · English')).toBeTruthy();
  expect(screen.getByRole('img', { name: 'Waiting for you' })).toBeTruthy();
  expect(screen.getByRole('img', { name: '1 passed, 0 in progress, 1 check in total' })).toBeTruthy();
  expect(screen.getByRole('img', { name: '2 passed, 1 in progress, 4 checks in total' })).toBeTruthy();
  system.mockReturnValue('fr-FR');
  act(() => { window.dispatchEvent(new Event('languagechange')); });
  expect(screen.getByRole('radio', { name: '跟随系统', checked: true })).toBe(radio);
  expect(screen.getByRole('radio', { name: '简体中文' })).toBe(chinese);
  expect(screen.getByRole('radio', { name: 'English' })).toBe(english);
  expect(screen.getByText('当前语言 · 简体中文')).toBeTruthy();
  expect(screen.getByRole('img', { name: '等你决定' })).toBeTruthy();
  expect(screen.getByRole('img', { name: '通过 2 项，检查中 1 项，共 4 项' })).toBeTruthy();
  await user.click(chinese);
  expect(screen.queryByText('当前语言 · 简体中文')).toBeNull();
  expect(localStorage.getItem('language')).toBe('zh-CN');
});

test('the gallery retains its focused link when switching languages', async () => {
  setLanguage('zh-CN');
  render(<BackendContext value={new SampleBackend()}><States/></BackendContext>);
  const link = await screen.findByRole('link', { name: '常用' });
  link.focus();
  act(() => { setLanguage('en'); });
  expect(document.activeElement).toBe(link);
  expect(screen.getByRole('link', { name: 'General' })).toBe(link);
  expect(screen.getByRole('link', { name: 'Memory · Empty' }).getAttribute('href')).toBe('#/manage/memory?scene=empty');
});
