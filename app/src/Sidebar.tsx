import { useEffect, useState } from "react";
import { BlobAvatar } from "blob-avatar";
import { Plus, Refresh, SidebarLeft } from "reicon-react";
import type { Bot } from "./api";
import { moodOf, seedOf } from "./mood";
import logo from "../src-tauri/icon.svg";

type Props = {
  bots: Bot[];
  selected: string | null;
  now: number;
  collapsed: boolean;
  wave: number;
  refreshing: boolean;
  onSelect: (id: string) => void;
  onAdd: () => void;
  onRefresh: () => void;
  onToggle: () => void;
};

export function Sidebar({ bots, selected, now, collapsed, wave, refreshing, onSelect, onAdd, onRefresh, onToggle }: Props) {
  return (
    <nav className="sidebar" aria-label="Bots">
      <div className="sidebar-top" data-tauri-drag-region>
        <button className="ghost-icon" onClick={onToggle} aria-label={collapsed ? "Open the sidebar" : "Close the sidebar"} title={collapsed ? "Open the sidebar" : "Close the sidebar"}>
          <SidebarLeft weight="Filled" size={20} className={collapsed ? "flip" : undefined} />
        </button>
        <span className="wordmark" data-tauri-drag-region>
          <img src={logo} alt="" width={32} height={32} draggable={false} data-tauri-drag-region />
          kommit
        </span>
      </div>
      <ul className="bot-list">
        {bots.map((bot, index) => (
          <BotRow
            key={bot.id}
            bot={bot}
            now={now}
            selected={bot.id === selected}
            collapsed={collapsed}
            wave={wave}
            delay={index * 90}
            onSelect={() => onSelect(bot.id)}
          />
        ))}
      </ul>
      <div className="sidebar-bottom">
        <button className={`ghost-icon refresh${refreshing ? " spinning" : ""}`} onClick={onRefresh} aria-label="Refresh" title="Refresh">
          <Refresh weight="Filled" size={20} />
        </button>
        <button className="ghost-icon add" onClick={onAdd} aria-label="Add a bot" title="Add a bot">
          <Plus weight="Filled" size={20} />
          <span className="add-label">New bot</span>
        </button>
      </div>
    </nav>
  );
}

function BotRow({ bot, now, selected, collapsed, wave, delay, onSelect }: {
  bot: Bot;
  now: number;
  selected: boolean;
  collapsed: boolean;
  wave: number;
  delay: number;
  onSelect: () => void;
}) {
  const mood = moodOf(bot, now);
  const [hopping, setHopping] = useState(false);
  useEffect(() => {
    if (wave === 0) return;
    const start = window.setTimeout(() => setHopping(true), delay);
    const stop = window.setTimeout(() => setHopping(false), delay + 1100);
    return () => {
      window.clearTimeout(start);
      window.clearTimeout(stop);
    };
  }, [wave, delay]);
  return (
    <li>
      <button className={`bot-row${selected ? " selected" : ""}${hopping ? " hop" : ""}`} onClick={onSelect} aria-current={selected ? "page" : undefined} title={collapsed ? `${bot.name}: ${mood.line}` : undefined}>
        <span className="row-blob">
          <BlobAvatar
            shape={bot.look.shape as never}
            color={bot.look.color}
            expression={(hopping ? "excited" : mood.expression) as never}
            animation={hopping ? "jump.1.1" : mood.animation}
            seed={seedOf(bot.id)}
            size={54}
            paused={mood.kind === "paused" && !hopping}
            aria-hidden
          />
          <span className={`row-dot dot-${mood.kind}`} aria-hidden />
        </span>
        <span className="bot-row-text">
          <span className="bot-row-name">{bot.name}</span>
          <span className={`bot-row-mood mood-${mood.kind}`}>{mood.line}</span>
        </span>
      </button>
    </li>
  );
}
