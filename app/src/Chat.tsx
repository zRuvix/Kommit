import { useEffect, useRef, useState } from "react";
import { BlobAvatar } from "blob-avatar";
import { Bolt, Check, CloudUpload, Sparkles, Warning } from "reicon-react";
import type { Bot, BotEvent } from "./api";
import { moodOf, runsOf, seedOf, since, triggerText, type Run } from "./mood";

/** A bot's runs as a conversation: the agent speaks on the right, the bot answers on the left. */
export function Chat({ bot, now }: { bot: Bot; now: number }) {
  const runs = runsOf(bot.events).reverse();
  const end = useRef<HTMLDivElement>(null);
  const last = bot.events.at(-1)?.ms;

  useEffect(() => {
    end.current?.scrollIntoView({ block: "end" });
  }, [last, bot.running]);

  if (runs.length === 0) {
    const waiting = moodOf(bot, now).line.toLowerCase();
    return (
      <div className="chat chat-empty" style={{ ["--bot" as string]: bot.look.color }}>
        <BlobAvatar shape={bot.look.shape as never} color={bot.look.color} expression="curious" animation="idle.2.4,question.2" seed={seedOf(bot.id)} size={96} gaze aria-hidden />
        <p>
          {bot.name} is {waiting}. Runs show up here as a conversation.
        </p>
      </div>
    );
  }

  return (
    <div className="chat" aria-label="Activity" role="log" style={{ ["--bot" as string]: bot.look.color }}>
      {runs.map((run) => (run.skippedOnly ? <Skipped key={run.id} run={run} now={now} /> : <Exchange key={run.id} bot={bot} run={run} now={now} />))}
      <div ref={end} />
    </div>
  );
}

function Skipped({ run, now }: { run: Run; now: number }) {
  const reason = run.events.find((event) => event.type === "skipped");
  return (
    <p className="system-note">
      {triggerText(run.trigger)}, skipped: {reason?.type === "skipped" ? reason.reason.replace(/\.$/, "") : ""}, {since(run.ms, now)}
    </p>
  );
}

function Exchange({ bot, run, now }: { bot: Bot; run: Run; now: number }) {
  const pick = <T extends BotEvent["type"]>(type: T) => run.events.filter((event): event is Extract<BotEvent, { type: T }> => event.type === type);
  const started = pick("run_started")[0];
  const finished = pick("run_finished")[0];
  const commits = pick("commit");
  const push = pick("push")[0];
  const report = pick("report").at(-1);
  const steps = run.events.filter((event) => event.type === "tool" || event.type === "tool_failed");
  const working = !finished && bot.running;
  const agent = run.trigger === "claude" || run.trigger === "codex";

  return (
    <div className="exchange">
      <p className="stamp">{since(run.ms, now)}</p>

      {agent && started?.agent_message ? (
        <div className="line right">
          <div className="bubble agent-bubble">
            {started.request && <p className="asked">You asked: {started.request}</p>}
            <Clamp text={started.agent_message} />
          </div>
          <span className={`agent-face ${run.trigger}`} title={run.trigger === "codex" ? "Codex" : "Claude Code"}>
            {run.trigger === "codex" ? <Bolt weight="Filled" size={18} /> : <Sparkles weight="Filled" size={18} />}
          </span>
        </div>
      ) : (
        <p className="system-note">{triggerText(run.trigger)}</p>
      )}

      <div className="line left">
        <span className="bot-face">
          <BlobAvatar
            shape={bot.look.shape as never}
            color={bot.look.color}
            expression={(working ? "focused" : finished?.status === "failed" ? "worried" : finished?.status === "committed" ? "happy" : "content") as never}
            animation={working ? "thinking.2.6" : "idle.2.4"}
            seed={seedOf(bot.id)}
            size={34}
            paused={!working}
            aria-hidden
          />
        </span>
        <div className={`bubble bot-bubble${finished?.status === "failed" ? " failed" : ""}`}>
          {working && (
            <p className="typing" aria-label="Committing">
              <span />
              <span />
              <span />
            </p>
          )}
          {commits.length > 0 && (
            <ul className="commits">
              {commits.map((commit) => (
                <li key={commit.sha}>
                  <Check weight="Filled" size={16} className="commit-icon" />
                  <span className="subject">{commit.subject}</span>
                  <code className="sha">{commit.sha.slice(0, 7)}</code>
                </li>
              ))}
            </ul>
          )}
          {push && (
            <p className={push.ok ? "pushed" : "push-failed"}>
              <CloudUpload weight="Filled" size={16} />
              {push.ok ? `Pushed. ${push.detail}` : `Push failed: ${push.detail}`}
            </p>
          )}
          {finished?.status === "nothing" && <p className="muted">{report?.text ?? "Nothing to commit."}</p>}
          {finished?.status === "failed" && finished.error && !push && (
            <p className="failed-text">
              <Warning weight="Filled" size={16} />
              {finished.error}
            </p>
          )}
          {finished?.status === "committed" && report && <Leftovers text={report.text} />}
          {steps.length > 0 && (
            <details className="steps">
              <summary>
                {steps.length} Git {steps.length === 1 ? "step" : "steps"}
              </summary>
              <ol>
                {steps.map((step, index) => (
                  <li key={index} className={step.type === "tool_failed" ? "step-failed" : undefined}>
                    <code>{step.name}</code> {step.type === "tool" ? step.summary : step.error}
                  </li>
                ))}
              </ol>
            </details>
          )}
          {!working && !finished && <p className="muted">This run stopped without finishing.</p>}
        </div>
      </div>
    </div>
  );
}

function Clamp({ text }: { text: string }) {
  const [open, setOpen] = useState(false);
  const long = text.length > 320;
  return (
    <>
      <p className={`said${long && !open ? " clamped" : ""}`}>{text}</p>
      {long && (
        <button className="text-button small" onClick={() => setOpen((value) => !value)}>
          {open ? "Show less" : "Show all"}
        </button>
      )}
    </>
  );
}

/** The bot's report lists commits (already shown) and what it left out: show only the latter. */
function Leftovers({ text }: { text: string }) {
  const lines = text
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line && !/^[0-9a-f]{7,40}\b/i.test(line) && !/^nothing left/i.test(line));
  if (lines.length === 0) return null;
  return <p className="muted">{lines.join(" ")}</p>;
}
