export interface ModelProfile {
  name: string;
  service: string;
  address: string;
  context: number;
  tools: string;
  images: string;
  edits: string;
  reasoning: string;
  results: Array<{ name: string; failure?: string }>;
  advice: string;
  accuracy: number;
  speed: number;
  tested: string;
}

export interface SettingsData {
  project: string;
  version: string;
  models: ModelProfile[];
  current: string;
  preferences: {
    showHints: boolean;
    keepDrafts: boolean;
    checkTests: boolean;
    checkFormatting: boolean;
    reviewMemory: boolean;
    evaluatePacks: boolean;
    notifyApproval: boolean;
    notifyCompletion: boolean;
    notifyUpdates: boolean;
  };
}

export type SettingsAction =
  | { type: 'settings'; op: 'preference'; key: keyof SettingsData['preferences']; value: boolean }
  | { type: 'settings'; op: 'select' | 'retest'; model: string }
  | { type: 'settings'; op: 'address'; model: string; address: string };
