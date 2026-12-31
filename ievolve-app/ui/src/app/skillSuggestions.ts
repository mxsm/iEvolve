import { useLocalPreference, writePreference } from './localPreference';

// Only the menu preference lives in the webview. The host owns skill policy.
export function useSkillSuggestions(project: string) {
  const key = 'ievolve.skillSuggestions.' + project;
  const visible = useLocalPreference(key) !== 'off';
  return [visible, (on: boolean) => writePreference(key, on ? null : 'off')] as const;
}
