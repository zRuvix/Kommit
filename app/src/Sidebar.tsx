import { BlobAvatar } from "blob-avatar";
import type { Bot } from "./api";
import { moodOf, seedOf } from "./mood";

type Props = {
  bots: Bot[];
  selected: string | null;
  now: number;
  onSelect: (id: string) => void;
  onAdd: () => void;
};

export function Sidebar({ bots, selected, now, onSelect, onAdd }: Props) {
  return (
    <nav className="sidebar" aria-label="Bots">
      <div className="brand">
        <span className="wordmark">kommit</span>
        <button className="icon-button" onClick={onAdd} aria-label="Add a bot" title="Add a bot">
          <svg viewBox="0 0 20 20" width="18" height="18" aria-hidden="true">
            <path d="M10 4v12M4 10h12" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
          </svg>
        </button>
      </div>
      <ul className="bot-list">
        {bots.map((bot) => {
          const mood = moodOf(bot, now);
          return (
            <li key={bot.id}>
              <button
                className={`bot-row${bot.id === selected ? " selected" : ""}`}
                onClick={() => onSelect(bot.id)}
                aria-current={bot.id === selected ? "page" : undefined}
              >
                <BlobAvatar
                  shape={bot.look.shape as never}
                  color={bot.look.color}
                  expression={mood.expression as never}
                  animation={mood.animation}
                  seed={seedOf(bot.id)}
                  size={38}
                  paused={mood.kind === "paused"}
                  aria-hidden
                />
                <span className="bot-row-text">
                  <span className="bot-row-name">{bot.name}</span>
                  <span className={`bot-row-mood mood-${mood.kind}`}>{mood.line}</span>
                </span>
              </button>
            </li>
          );
        })}
      </ul>
    </nav>
  );
}
