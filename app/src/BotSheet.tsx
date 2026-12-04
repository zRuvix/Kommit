import { useEffect, useRef, useState } from "react";
import { BlobAvatar } from "blob-avatar";
import { Moon, Pause, Play, Share, Trash } from "reicon-react";
import type { Bot, BotPatch } from "./api";
import { moodOf } from "./mood";

const SHAPES = ["circle", "pebble", "squircle", "ghost", "cat", "bear", "bunny", "cloud", "droplet", "flower", "clover", "amoeba", "heart", "star", "leaf", "gem"];
const COLORS = ["#7FD8BE", "#A9A1F5", "#F7A88B", "#F5C451", "#8EC5FF", "#F49AC1", "#B8E07A", "#FFB86B", "#9AD7E8", "#D4B3FF"];

type Props = {
  bot: Bot;
  onChange: (patch: BotPatch) => void;
  onRun: () => void;
  onShare: () => void;
  onRemove: () => void;
  onClose: () => void;
};

/** Everything about one bot, in a sheet that drops from its title pill. */
export function BotSheet({ bot, onChange, onRun, onShare, onRemove, onClose }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const [confirmRemove, setConfirmRemove] = useState(false);
  const working = moodOf(bot, Date.now()).kind === "working";

  useEffect(() => {
    const away = (event: MouseEvent) => {
      const target = event.target as HTMLElement;
      if (ref.current && !ref.current.contains(target) && !target.closest(".title-bot")) onClose();
    };
    const escape = (event: KeyboardEvent) => event.key === "Escape" && onClose();
    document.addEventListener("mousedown", away);
    document.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener("mousedown", away);
      document.removeEventListener("keydown", escape);
    };
  }, [onClose]);

  return (
    <div className="sheet" ref={ref} role="dialog" aria-label={`${bot.name} settings`}>
      <Name value={bot.name} onSave={(name) => onChange({ name })} />
      <p className="sheet-repo">
        <code>{bot.repo}</code>
      </p>

      <div className="sheet-actions">
        <button className="pill-button strong" onClick={onRun} disabled={working}>
          <Play weight="Filled" size={18} />
          {working ? "Committing…" : "Commit now"}
        </button>
        <button className="pill-button" onClick={() => onChange({ paused: !bot.paused })}>
          {bot.paused ? <Moon weight="Filled" size={18} /> : <Pause weight="Filled" size={18} />}
          {bot.paused ? "Wake up" : "Pause"}
        </button>
        <button className="pill-button" onClick={onShare}>
          <Share weight="Filled" size={18} />
          Share
        </button>
      </div>

      <div className="sheet-switches">
        <Switch label="Push after committing" hint="The branch you're on, never forced" on={bot.push} onChange={(push) => onChange({ push })} />
        <Switch
          label="After Claude Code"
          hint={bot.triggers.claude && !bot.claude_hook ? "Hook missing: switch off and on" : "When a response finishes here"}
          on={bot.triggers.claude}
          onChange={(claude) => onChange({ claude })}
        />
        <Switch label="After Codex" hint="When a response finishes here" on={bot.triggers.codex} onChange={(codex) => onChange({ codex })} />
        <Switch
          label="When files go quiet"
          hint={bot.triggers.quiet ? <QuietMinutes secs={bot.quiet_secs} onChange={(quietSecs) => onChange({ quietSecs })} /> : "For edits made anywhere else"}
          on={bot.triggers.quiet}
          onChange={(quiet) => onChange({ quiet })}
        />
      </div>

      <div className="sheet-look">
        <div className="shape-grid">
          {SHAPES.map((shape) => (
            <button key={shape} className={`shape${shape === bot.look.shape ? " chosen" : ""}`} onClick={() => onChange({ avatar: { ...bot.look, shape } })} aria-label={shape} title={shape}>
              <BlobAvatar shape={shape as never} color={bot.look.color} expression="neutral" size={30} paused aria-hidden />
            </button>
          ))}
        </div>
        <div className="swatches">
          {COLORS.map((color) => (
            <button
              key={color}
              className={`swatch${color.toLowerCase() === bot.look.color.toLowerCase() ? " chosen" : ""}`}
              style={{ background: color }}
              onClick={() => onChange({ avatar: { ...bot.look, color } })}
              aria-label={`Color ${color}`}
            />
          ))}
        </div>
      </div>

      <div className="sheet-remove">
        {confirmRemove ? (
          <>
            <span>Remove {bot.name}? Its hooks come out; your commits and its log stay.</span>
            <button className="pill-button danger" onClick={onRemove}>
              <Trash weight="Filled" size={16} />
              Remove
            </button>
            <button className="pill-button" onClick={() => setConfirmRemove(false)}>
              Keep it
            </button>
          </>
        ) : (
          <button className="text-button" onClick={() => setConfirmRemove(true)}>
            <Trash weight="Filled" size={16} />
            Remove this bot
          </button>
        )}
      </div>
    </div>
  );
}

function Name({ value, onSave }: { value: string; onSave: (name: string) => void }) {
  const [draft, setDraft] = useState(value);
  useEffect(() => setDraft(value), [value]);
  const save = () => {
    const name = draft.trim();
    if (name && name !== value) onSave(name);
    else setDraft(value);
  };
  return (
    <input
      className="sheet-name"
      value={draft}
      aria-label="Bot name"
      maxLength={60}
      onChange={(event) => setDraft(event.target.value)}
      onBlur={save}
      onKeyDown={(event) => {
        if (event.key === "Enter") event.currentTarget.blur();
        if (event.key === "Escape") {
          setDraft(value);
          event.currentTarget.blur();
        }
      }}
    />
  );
}

function Switch({ label, hint, on, onChange }: { label: string; hint: React.ReactNode; on: boolean; onChange: (on: boolean) => void }) {
  return (
    <div className="switch-row">
      <button className={`switch${on ? " on" : ""}`} role="switch" aria-checked={on} aria-label={label} onClick={() => onChange(!on)}>
        <span className="knob" />
      </button>
      <div>
        <p className="switch-label">{label}</p>
        <div className="switch-hint">{hint}</div>
      </div>
    </div>
  );
}

function QuietMinutes({ secs, onChange }: { secs: number; onChange: (secs: number) => void }) {
  const [draft, setDraft] = useState(String(Math.round(secs / 60)));
  useEffect(() => setDraft(String(Math.round(secs / 60))), [secs]);
  const save = () => {
    const minutes = Number(draft);
    if (Number.isFinite(minutes) && minutes >= 1 && minutes <= 1440) onChange(Math.round(minutes * 60));
    else setDraft(String(Math.round(secs / 60)));
  };
  return (
    <label className="quiet-minutes">
      After
      <input type="number" min={1} max={1440} value={draft} onChange={(event) => setDraft(event.target.value)} onBlur={save} onKeyDown={(event) => event.key === "Enter" && event.currentTarget.blur()} />
      quiet minutes, while Kommit is open
    </label>
  );
}
