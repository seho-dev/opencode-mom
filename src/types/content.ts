// User-editable content resources: behavior documents and slash commands.
// behavior.ts + commands.ts merged here.

export type BehaviorDocument = {
  path: string;
  resolvedPath: string | null;
  content: string;
  exists: boolean;
};

export type BehaviorUpdate = {
  content: string;
  expectedPath: string | null;
  expectedContent: string | null;
};

export type SlashCommandEntry = {
  id: string;
  name: string;
  description?: string;
  agent?: string;
  model?: string;
  subagent?: boolean;
  parseError?: string | null;
  sourcePath: string;
  resolvedPath: string;
  content: string;
};

export type SlashCommandList = { data: SlashCommandEntry[]; diagnostics: string[] };

export type SlashCommandDraft = { name: string; content: string };

export type SlashCommandUpdate = { id: string; content: string; expectedPath: string; expectedContent: string };

export type SlashCommandDelete = { id: string; expectedPath: string; expectedContent: string };
