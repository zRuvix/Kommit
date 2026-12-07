import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type Trigger = "claude" | "codex" | "t3-code" | "grok-build" | "antigravity" | "quiet" | "manual";
export type RunStatus = "committed" | "nothing" | "failed";

export type EventKind =
  | { type: "run_started"; trigger: Trigger; branch?: string; request?: string; agent_message?: string }
  | { type: "tool"; name: string; summary: string }
  | { type: "tool_failed"; name: string; error: string }
  | { type: "commit"; sha: string; subject: string }
  | { type: "push"; ok: boolean; detail: string }
  | { type: "report"; text: string }
  | { type: "skipped"; trigger: Trigger; reason: string }
  | { type: "run_finished"; status: RunStatus; commits: number; error?: string };

export type BotEvent = { at: string; ms: number; run: string } & EventKind;

export type Avatar = { shape: string; color: string };

export type Bot = {
  id: string;
  name: string;
  repo: string;
  push: boolean;
  triggers: { claude: boolean; codex: boolean; t3: boolean; grok: boolean; antigravity: boolean; quiet: boolean };
  quiet_secs: number;
  paused: boolean;
  created_ms: number;
  look: Avatar;
  claude_hook: boolean;
  running: boolean;
  events: BotEvent[];
};

export type BotPatch = Partial<{
  name: string;
  push: boolean;
  claude: boolean;
  codex: boolean;
  quiet: boolean;
  quietSecs: number;
  paused: boolean;
  avatar: Avatar;
}>;

export type Overview = {
  config_path: string;
  model?: string;
  endpoint?: string;
  api_key?: string;
  problem?: string;
  cli?: string;
  codex_hook: boolean;
};

export const api = {
  listBots: () => invoke<Bot[]>("list_bots"),
  addBot: (dir: string, name?: string) =>
    invoke<{ bot: Bot; codex_review: boolean }>("add_bot", { dir, name }),
  updateBot: (id: string, patch: BotPatch) =>
    invoke<{ bot: Bot; codex_review: boolean }>("update_bot", { id, patch }),
  removeBot: (id: string) => invoke<void>("remove_bot", { id }),
  runBot: (id: string) => invoke<void>("run_bot", { id }),
  overview: () => invoke<Overview>("overview"),
};

export function onBotEvents(handler: (id: string, events: BotEvent[]) => void): Promise<UnlistenFn> {
  return listen<{ id: string; events: BotEvent[] }>("bot-events", (event) =>
    handler(event.payload.id, event.payload.events),
  );
}

export function onBotRunning(handler: (id: string, running: boolean) => void): Promise<UnlistenFn> {
  return listen<[string, boolean]>("bot-running", (event) => handler(...event.payload));
}

export function onBotsChanged(handler: () => void): Promise<UnlistenFn> {
  return listen("bots-changed", handler);
}

export function onAppError(handler: (message: string) => void): Promise<UnlistenFn> {
  return listen<string>("app-error", (event) => handler(event.payload));
}
