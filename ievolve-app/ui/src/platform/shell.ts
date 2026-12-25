// The only place that talks to Tauri. In a plain browser every call does nothing,
// so pages can also be developed without the shell.
import { invoke, isTauri } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';

export const inShell = isTauri;

async function command(name: string): Promise<void> {
  if (isTauri()) await invoke(name);
}

export function quit() { return command('quit'); }
export function dismiss() { return command('dismiss'); }
export function showMain() { return command('show_main'); }
export function showApproval() { return command('show_approval'); }
export function showSplash() { return command('show_splash'); }
export function splashFinished() { return command('splash_finished'); }

/** Tells the shell that the first page is on screen. */
export async function uiReady(): Promise<void> {
  if (isTauri()) await invoke('ui_ready');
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
