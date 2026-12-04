import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { BlobAvatar } from "blob-avatar";
import type { Bot } from "./api";
import { moodOf, runsOf, seedOf, triggerText } from "./mood";

const appWindow = getCurrentWindow();

type Props = {
  bot: Bot | null;
  now: number;
  onShared: (message: string, tone?: "plain" | "bad") => void;
};

/** The window's own title bar: drag anywhere empty, double-click to maximize. */
export function TitleBar({ bot, now, onShared }: Props) {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    appWindow.isMaximized().then(setMaximized);
    const resized = appWindow.onResized(() => appWindow.isMaximized().then(setMaximized));
    return () => {
      resized.then((unlisten) => unlisten());
    };
  }, []);

  const share = async () => {
    if (!bot) return;
    const summary = summaryOf(bot);
    if (!summary) {
      onShared(`${bot.name} hasn't committed anything yet.`);
      return;
    }
    try {
      await navigator.clipboard.writeText(summary);
      onShared("Copied the latest run. Paste it anywhere.");
    } catch {
      onShared("Couldn't reach the clipboard. Try again.", "bad");
    }
  };

  const mood = bot ? moodOf(bot, now) : null;

  return (
    <header className="titlebar" data-tauri-drag-region>
      <div className="titlebar-center" data-tauri-drag-region>
        {bot && mood && (
          <>
            <span className="title-pill" data-tauri-drag-region>
              <BlobAvatar
                shape={bot.look.shape as never}
                color={bot.look.color}
                expression={mood.expression as never}
                animation={mood.animation}
                seed={seedOf(bot.id)}
                size={24}
                paused={mood.kind === "paused"}
                aria-hidden
              />
              <span className="title-name">{bot.name}</span>
            </span>
            <button className="title-share" onClick={share}>
              Share
            </button>
          </>
        )}
      </div>
      <div className="window-buttons">
        <button className="window-button" onClick={() => appWindow.minimize()} aria-label="Minimize">
          <svg viewBox="0 0 10 10" aria-hidden="true">
            <path d="M0 5h10" />
          </svg>
        </button>
        <button className="window-button" onClick={() => appWindow.toggleMaximize()} aria-label={maximized ? "Restore" : "Maximize"}>
          {maximized ? (
            <svg viewBox="0 0 10 10" aria-hidden="true">
              <path d="M2.5 .5h7v7M.5 2.5h7v7h-7z" />
            </svg>
          ) : (
            <svg viewBox="0 0 10 10" aria-hidden="true">
              <path d="M.5 .5h9v9h-9z" />
            </svg>
          )}
        </button>
        <button className="window-button close" onClick={() => appWindow.close()} aria-label="Close to tray" title="Close (Kommit keeps running in the tray)">
          <svg viewBox="0 0 10 10" aria-hidden="true">
            <path d="M0 0l10 10M10 0L0 10" />
          </svg>
        </button>
      </div>
    </header>
  );
}

/** The newest run with commits, as plain text to paste into a chat or a PR. */
function summaryOf(bot: Bot): string | null {
  const run = runsOf(bot.events).find((candidate) => candidate.events.some((event) => event.type === "commit"));
  if (!run) return null;
  const lines = [`${bot.name}: ${triggerText(run.trigger).toLowerCase()}, ${new Date(run.ms).toLocaleString()}`];
  for (const event of run.events) {
    if (event.type === "commit") lines.push(`- ${event.sha.slice(0, 7)} ${event.subject}`);
    if (event.type === "push") lines.push(event.ok ? `Pushed. ${event.detail}` : `Push failed: ${event.detail}`);
  }
  return lines.join("\n");
}
