import type { NativeProvider } from './generated';

export const providerName: Record<NativeProvider, string> = { openai: 'OpenAI', deepseek: 'DeepSeek' };

export function displayName(id: string) {
  if (id === 'deepseek-flash') return 'DeepSeek Flash';
  if (id === 'deepseek-v4-pro') return 'DeepSeek V4 Pro';
  return id.replace(/^gpt-([\d.]+)-([a-z])/, (_, version, first) => 'GPT-' + version + ' ' + first.toUpperCase());
}

export function knownEffort(value: string) {
  return value === 'none' || value === 'low' || value === 'medium' ||
    value === 'high' || value === 'xhigh' || value === 'max';
}
