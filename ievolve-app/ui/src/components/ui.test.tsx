import { cleanup, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import { Button, CheckBars, ChoiceMenu, IconButton, Mark, Options, Segmented, Switch } from './ui';

afterEach(cleanup);

test('keyboard can activate controls, move through radio options and open, cancel or commit a menu', async () => {
  const user = userEvent.setup();
  const change = vi.fn();
  const click = vi.fn();
  render(<>
    <Button onClick={click}>确定</Button>
    <IconButton icon="plus" label="添加" onClick={click}/>
    <Switch on={false} label="提示" onChange={change}/>
    <Segmented value="a" options={[['a', '左'], ['b', '右']]} label="位置" onChange={change}/>
    <Options label="范围" value="a" options={[{ key: 'a', title: '一个' }, { key: 'b', title: '全部' }]} onChange={change}/>
    <ChoiceMenu label="主题" value="a" options={[{ key: 'a', name: '深' }, { key: 'b', name: '浅' }]} onChange={change}/>
  </>);
  await user.keyboard('{Tab}{Enter}{Tab} {Tab} ');
  expect(click).toHaveBeenCalledTimes(2);
  expect(change).toHaveBeenCalledWith(true);
  await user.keyboard('{Tab}{Tab}{Enter}{Tab}{ArrowRight}');
  expect(change.mock.calls.slice(-2)).toEqual([['b'], ['b']]);
  expect(document.activeElement?.textContent).toContain('全部');
  await user.keyboard('{Tab}{Enter}{ArrowDown}{Escape}');
  expect(document.activeElement).toBe(screen.getByRole('button', { name: '主题' }));
  await user.keyboard('{Enter}{ArrowUp}{Enter}');
  expect(change).toHaveBeenCalledTimes(4);
  expect(change).toHaveBeenLastCalledWith('b');
});

test('status and check progress have accessible names', () => {
  render(<><Mark kind="ask" label/><CheckBars passed={2} running={1} total={4}/></>);
  expect(screen.getByRole('img', { name: '等你决定' })).toBeTruthy();
  expect(screen.getByRole('img', { name: '通过 2 项，检查中 1 项，共 4 项' })).toBeTruthy();
});
