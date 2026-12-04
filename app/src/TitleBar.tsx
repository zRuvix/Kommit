import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { BlobAvatar } from "blob-avatar";
import { Maximize4, Minus, X } from "reicon-react";
import type { Bot } from "./api";
import { moodOf, seedOf } from "./mood";

const appWindow = getCurrentWindow();

type Props = {
  bot: Bot | null;
  now: number;
  spinning: boolean;
  sheetOpen: boolean;
  onToggleSheet: () => void;
};

/** The window's own title bar: drag anywhere empty, double-click to maximize. */
export function TitleBar({ bot, now, spinning, sheetOpen, onToggleSheet }: Props) {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    appWindow.isMaximized().then(setMaximized);
    const resized = appWindow.onResized(() => appWindow.isMaximized().then(setMaximized));
    return () => {
      resized.then((unlisten) => unlisten());
    };
  }, []);

  const mood = bot ? moodOf(bot, now) : null;

  return (
    <header className="titlebar" data-tauri-drag-region>
      {bot && mood && (
        <button className={`title-bot${sheetOpen ? " open" : ""}`} onClick={onToggleSheet} aria-expanded={sheetOpen} aria-label={`${bot.name} settings`}>
          <span className="title-blob">
            <BlobAvatar
              shape={bot.look.shape as never}
              color={bot.look.color}
              expression={(spinning ? "excited" : mood.expression) as never}
              animation={spinning ? "spin.1.1" : mood.animation}
              seed={seedOf(bot.id)}
              size={112}
              paused={mood.kind === "paused" && !spinning}
              aria-hidden
            />
          </span>
          <span className="title-pill">{bot.name}</span>
        </button>
      )}
      <div className="window-buttons">
        <button className="window-button" onClick={() => appWindow.minimize()} aria-label="Minimize">
          <Minus weight="Filled" size={16} />
        </button>
        <button className="window-button" onClick={() => appWindow.toggleMaximize()} aria-label={maximized ? "Restore" : "Maximize"}>
          <Maximize4 weight="Filled" size={14} />
        </button>
        <button className="window-button close" onClick={() => appWindow.close()} aria-label="Close to tray" title="Close (Kommit keeps running in the tray)">
          <X weight="Filled" size={16} />
        </button>
      </div>
    </header>
  );
}
