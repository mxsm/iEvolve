// The only place that talks to Tauri. In a plain browser every call does nothing,
// so pages can also be developed without the shell.
import { invoke, isTauri } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import type { Locale } from '../i18n/language';
import type { Invoke } from '../backend/runtime';

export const invokeRuntime: Invoke = (command, args) => invoke(command, args);

export const inShell = isTauri;

export type BrowserInput =
  | {kind:'navigate'; url:string}
  | {kind:'reload'|'back'|'forward'}
  | {kind:'pointer'; action:'move'|'down'|'up'; x:number; y:number; count:number; pressed:boolean}
  | {kind:'wheel'; x:number; y:number; dx:number; dy:number}
  | {kind:'type'; text:string}
  | {kind:'key'; key:string; code:string; vk:number; modifiers:number};

export type Viewport = {width:number; height:number; scale:number};
export type Frame = {url:string; title:string; back:boolean; forward:boolean; pixels:string};
export function renderPage(id:number, viewport:Viewport, events:BrowserInput[]) {
  if (!isTauri()) return Promise.reject('unavailable');
  return invoke<Frame>('side_browser',{request:{kind:'frame',id,...viewport,events}});
}
export function closePage(id:number) {
  if (isTauri()) void invoke('side_browser',{request:{kind:'close',id}}).catch(() => undefined);
}

async function command(name: string): Promise<void> {
  if (isTauri()) await invoke(name);
}

export function quit() { return command('quit'); }
export function dismiss() { return command('dismiss'); }
export async function showMain(route?: string) {
  if (isTauri()) await invoke('show_main', { route });
}
export function showApproval() { return command('show_approval'); }
export function showSplash() { return command('show_splash'); }
export function splashFinished() { return command('splash_finished'); }

/** Only the main window can report first paint and the effective display language. */
export async function uiReady(locale: Locale): Promise<string | null> {
  return isTauri() ? invoke<string | null>('ui_ready', { locale }) : null;
}

export async function minimize(): Promise<void> {
  if (isTauri()) await getCurrentWindow().minimize();
}

export async function toggleMaximize(): Promise<void> {
  if (isTauri()) await getCurrentWindow().toggleMaximize();
}

export async function close(): Promise<void> {
  if (isTauri()) await getCurrentWindow().close();
}

export async function isMaximized(): Promise<boolean> {
  return isTauri() && getCurrentWindow().isMaximized();
}
