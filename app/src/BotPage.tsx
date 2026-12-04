import { useEffect, useRef, useState } from "react";
import { BlobAvatar } from "blob-avatar";
import type { Avatar, Bot, BotPatch } from "./api";
import { moodOf, seedOf } from "./mood";
import { Timeline } from "./Timeline";

const SHAPES = ["circle", "pebble", "squircle", "ghost", "cat", "bear", "bunny", "cloud", "droplet", "flower", "clover", "amoeba", "heart", "star", "leaf", "gem"];
const COLORS = ["#7FD8BE", "#A9A1F5", "#F7A88B", "#F5C451", "#8EC5FF", "#F49AC1", "#B8E07A", "#FFB86B", "#9AD7E8", "#D4B3FF"];

type Props = {
  bot: Bot;
  now: number;
  onChange: (patch: BotPatch) => void;
  onRun: () => void;
  onRemove: () => void;
};

export function BotPage({ bot, now, onChange, onRun, onRemove }: Props) {
  const mood = moodOf(bot, now);
  const [picking, setPicking] = useState(false);
  const [confirmRemove, setConfirmRemove] = useState(false);
  const branch = [...bot.events].reverse().find((event) => event.type === "run_started");

  return (
    <article className="bot-page" style={{ ["--bot" as string]: bot.look.color }}>
      <header className="bot-head">
        <div className="bot-portrait">
          <button className="portrait-button" onClick={() => setPicking((value) => !value)} aria-label="Change how this bot looks" aria-expanded={picking}>
            <BlobAvatar
              shape={bot.look.shape as never}
              color={bot.look.color}
              expression={mood.expression as never}
              animation={mood.animation}
              seed={seedOf(bot.id)}
              size={112}
              gaze
              paused={mood.kind === "paused"}
              aria-hidden
            />
          </button>
          {picking && <LookPicker look={bot.look} onPick={(avatar) => onChange({ avatar })} onClose={() => setPicking(false)} />}
        </div>
        <div className="bot-title">
          <Name value={bot.name} onSave={(name) => onChange({ name })} />
          <p className="bot-where">
            <code>{bot.repo}</code>
            {branch?.type === "run_started" && branch.branch && <span className="branch">on {branch.branch}</span>}
          </p>
          <p className={`bot-mood mood-${mood.kind}`}>{mood.line}</p>
        </div>
        <div className="bot-actions">
          <button className="button primary" onClick={onRun} disabled={mood.kind === "working"}>
            {mood.kind === "working" ? "Committing…" : "Commit now"}
          </button>
          <button className="button" onClick={() => onChange({ paused: !bot.paused })}>
            {bot.paused ? "Wake up" : "Pause"}
          </button>
        </div>
      </header>

      <section className="settings" aria-label="Settings">
        <Switch label="Push after committing" hint="Pushes the branch you're on, never forces" on={bot.push} onChange={(push) => onChange({ push })} />
        <Switch
          label="After Claude Code"
          hint={bot.triggers.claude && !bot.claude_hook ? "Hook missing: turn off and on to reinstall" : "Runs when a response finishes here"}
          on={bot.triggers.claude}
          onChange={(claude) => onChange({ claude })}
        />
        <Switch label="After Codex" hint="Runs when a response finishes here" on={bot.triggers.codex} onChange={(codex) => onChange({ codex })} />
        <Switch
          label="When files go quiet"
          hint={bot.triggers.quiet ? <QuietMinutes secs={bot.quiet_secs} onChange={(quietSecs) => onChange({ quietSecs })} /> : "For edits made outside Claude and Codex"}
          on={bot.triggers.quiet}
          onChange={(quiet) => onChange({ quiet })}
        />
      </section>

      <Timeline bot={bot} now={now} />

      <footer className="bot-foot">
        {confirmRemove ? (
          <p>
            Remove {bot.name}? Its hooks are taken out of the repository; your commits and its log stay.{" "}
            <button className="link danger" onClick={onRemove}>
              Remove bot
            </button>{" "}
            <button className="link" onClick={() => setConfirmRemove(false)}>
              Keep it
            </button>
          </p>
        ) : (
          <button className="link" onClick={() => setConfirmRemove(true)}>
            Remove this bot
          </button>
        )}
      </footer>
    </article>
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
      className="bot-name"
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
      minutes without edits, while Kommit is open
    </label>
  );
}

function LookPicker({ look, onPick, onClose }: { look: Avatar; onPick: (look: Avatar) => void; onClose: () => void }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const away = (event: MouseEvent) => {
      if (ref.current && !ref.current.parentElement?.contains(event.target as Node)) onClose();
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
    <div className="look-picker" ref={ref} role="dialog" aria-label="Bot look">
      <div className="shape-grid">
        {SHAPES.map((shape) => (
          <button key={shape} className={`shape${shape === look.shape ? " chosen" : ""}`} onClick={() => onPick({ ...look, shape })} aria-label={shape} title={shape}>
            <BlobAvatar shape={shape as never} color={look.color} expression="neutral" size={36} paused aria-hidden />
          </button>
        ))}
      </div>
      <div className="swatches">
        {COLORS.map((color) => (
          <button
            key={color}
            className={`swatch${color.toLowerCase() === look.color.toLowerCase() ? " chosen" : ""}`}
            style={{ background: color }}
            onClick={() => onPick({ ...look, color })}
            aria-label={`Color ${color}`}
          />
        ))}
      </div>
    </div>
  );
}
