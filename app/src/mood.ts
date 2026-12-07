import type { Bot, BotEvent, Trigger } from "./api";

export type Mood = {
  kind: "paused" | "working" | "failed" | "fresh" | "committed" | "idle" | "new";
  /** One line for the sidebar. */
  line: string;
  expression: string;
  animation: string;
};

const MINUTE = 60_000;

/** How a bot feels, from its settings and its latest run. */
export function moodOf(bot: Bot, now: number): Mood {
  if (bot.paused) {
    return { kind: "paused", line: "Paused", expression: "sleepy", animation: "sleep.2.4,snooze.2.6" };
  }
  const last = lastRun(bot.events);
  const started = last?.find((event) => event.type === "run_started");
  const finished = last?.find((event) => event.type === "run_finished");
  const inFlight = started && !finished && now - started.ms < 20 * MINUTE;
  if (bot.running || inFlight) {
    return { kind: "working", line: "Committing…", expression: "focused", animation: "thinking.2.6,loading.2" };
  }
  if (finished?.type === "run_finished") {
    const ago = since(finished.ms, now);
    if (finished.status === "failed") {
      const pushFailed = last?.some((event) => event.type === "push" && !event.ok);
      return {
        kind: "failed",
        line: `${pushFailed ? "Push failed" : "Run failed"} ${ago}`,
        expression: "worried",
        animation: "rain.2.4,idle.2.4",
      };
    }
    if (finished.status === "committed") {
      const fresh = now - finished.ms < 10 * MINUTE;
      const count = finished.commits === 1 ? "1 commit" : `${finished.commits} commits`;
      return fresh
        ? { kind: "fresh", line: `${count} ${ago}`, expression: "happy", animation: "check.1.8,idle.2.4,wink.1.6" }
        : { kind: "committed", line: `${count} ${ago}`, expression: "content", animation: "idle.2.4,wink.1.6" };
    }
    return { kind: "idle", line: `Nothing to commit ${ago}`, expression: "content", animation: "idle.2.4,wink.1.6" };
  }
  return { kind: "new", line: waitingFor(bot), expression: "curious", animation: "idle.2.4,wink.1.6" };
}

function waitingFor(bot: Bot): string {
  const { claude, codex, t3, grok, antigravity, quiet } = bot.triggers;
  const other = [t3 && "T3 Code", grok && "Grok Build", antigravity && "Antigravity"].filter(Boolean);
  if (other.length) return !claude && !codex && other.length === 1 ? `Waiting for ${other[0]}` : "Waiting for coding agents";
  if (claude && codex) return "Waiting for Claude or Codex";
  if (claude) return "Waiting for Claude Code";
  if (codex) return "Waiting for Codex";
  if (quiet) return "Waiting for quiet files";
  return "Runs only when you start it";
}

/** The events of the newest run, skipping trigger notes that never became a run. */
export function lastRun(events: BotEvent[]): BotEvent[] | undefined {
  for (let index = events.length - 1; index >= 0; index--) {
    const event = events[index];
    if (event.type === "skipped") continue;
    return events.filter((other) => other.run === event.run);
  }
  return undefined;
}

export type Run = {
  id: string;
  ms: number;
  trigger: Trigger;
  events: BotEvent[];
  skippedOnly: boolean;
};

/** Events grouped into runs, newest first. */
export function runsOf(events: BotEvent[]): Run[] {
  const byId = new Map<string, Run>();
  for (const event of events) {
    let run = byId.get(event.run);
    if (!run) {
      run = { id: event.run, ms: event.ms, trigger: "manual", events: [], skippedOnly: true };
      byId.set(event.run, run);
    }
    run.events.push(event);
    if (event.type === "run_started" || event.type === "skipped") run.trigger = event.trigger;
    if (event.type !== "skipped") run.skippedOnly = false;
  }
  return [...byId.values()].sort((a, b) => b.ms - a.ms);
}

/** blob-avatar's seed: 1 to 6 characters of 0-9a-z, so each bot blinks on its own rhythm. */
export function seedOf(id: string): string {
  return id.toLowerCase().replace(/[^0-9a-z]/g, "").slice(0, 6) || "1";
}

export function since(ms: number, now: number): string {
  const seconds = Math.max(0, Math.round((now - ms) / 1000));
  if (seconds < 45) return "just now";
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.round(minutes / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.round(hours / 24);
  return days < 30 ? `${days}d ago` : new Date(ms).toLocaleDateString();
}

export function triggerText(trigger: Trigger): string {
  switch (trigger) {
    case "claude":
      return "Claude Code finished";
    case "codex":
      return "Codex finished";
    case "t3-code":
      return "T3 Code finished";
    case "grok-build":
      return "Grok Build finished";
    case "antigravity":
      return "Antigravity finished";
    case "quiet":
      return "Files went quiet";
    case "manual":
      return "You ran it";
  }
}

/** The newest run with commits, as plain text to paste into a chat or a PR. */
export function summaryOf(bot: Bot): string | null {
  const run = runsOf(bot.events).find((candidate) => candidate.events.some((event) => event.type === "commit"));
  if (!run) return null;
  const lines = [`${bot.name}: ${triggerText(run.trigger).toLowerCase()}, ${new Date(run.ms).toLocaleString()}`];
  for (const event of run.events) {
    if (event.type === "commit") lines.push(`- ${event.sha.slice(0, 7)} ${event.subject}`);
    if (event.type === "push") lines.push(event.ok ? `Pushed. ${event.detail}` : `Push failed: ${event.detail}`);
  }
  return lines.join("\n");
}
