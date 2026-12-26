export interface Pack {
  id: string;
  name: string;
  version: number;
  description: string;
  when: string;
  limits: string;
  sources: string[];
  used: number;
  overhead: number;
  trials: Array<[scenario: string, before: boolean, after: boolean]>;
  enabled: boolean;
}
