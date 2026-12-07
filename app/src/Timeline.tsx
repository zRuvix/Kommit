import { useState } from "react";
import type { Bot, BotEvent } from "./api";
import { runsOf, since, triggerText, type Run } from "./mood";

export function Timeline({ bot, now }: { bot: Bot; now: number }) {
  const runs = runsOf(bot.events);
  if (runs.length === 0) {
    return (
      <section className="timeline empty-timeline">
        <p>
          Nothing yet. When {bot.triggers.claude && bot.triggers.codex ? "Claude Code or Codex" : bot.triggers.codex ? "Codex" : "Claude Code"}{" "}
          finishes a response in this repository, the run shows up here.
        </p>
      </section>
    );
  }
  return (
    <section className="timeline" aria-label="Activity">
      <ol className="rail">
        {runs.map((run) => (run.skippedOnly ? <Skipped key={run.id} run={run} now={now} /> : <RunCard key={run.id} run={run} now={now} running={bot.running} />))}
      </ol>
    </section>
  );
}

function Skipped({ run, now }: { run: Run; now: number }) {
  const reason = run.events.find((event) => event.type === "skipped");
  return (
    <li className="stop stop-skipped">
      <span className="node" aria-hidden />
      <p className="skipped">
        {triggerText(run.trigger)}, skipped: {reason?.type === "skipped" ? reason.reason.replace(/\.$/, "") : ""}
        <span className="when">{since(run.ms, now)}</span>
      </p>
    </li>
  );
}

function RunCard({ run, now, running }: { run: Run; now: number; running: boolean }) {
  const pick = <T extends BotEvent["type"]>(type: T) => run.events.filter((event): event is Extract<BotEvent, { type: T }> => event.type === type);
  const started = pick("run_started")[0];
  const finished = pick("run_finished")[0];
  const commits = pick("commit");
  const push = pick("push")[0];
  const report = pick("report").at(-1);
  const steps = run.events.filter((event) => event.type === "tool" || event.type === "tool_failed");
  const status: string = finished?.status ?? (running ? "working" : "unfinished");

  return (
    <li className={`stop stop-${status}`}>
      <span className="node" aria-hidden />
      <div className="run">
        <p className="run-head">
          <span className="run-trigger">{triggerText(run.trigger)}</span>
          <span className="when">{since(run.ms, now)}</span>
        </p>

        {started?.request && <p className="asked">You asked: {started.request}</p>}
        {started?.agent_message && <AgentMessage text={started.agent_message} trigger={run.trigger} />}

        {commits.length > 0 && (
          <ul className="commits">
            {commits.map((commit) => (
              <li key={commit.sha}>
                <span className="dot" aria-hidden />
                <code className="sha">{commit.sha.slice(0, 7)}</code>
                <span className="subject">{commit.subject}</span>
              </li>
            ))}
          </ul>
        )}

        {push && <p className={push.ok ? "pushed" : "push-failed"}>{push.ok ? `Pushed. ${push.detail}` : `Push failed: ${push.detail}`}</p>}

        {status === "working" && <p className="working">Reading the changes…</p>}
        {finished?.status === "nothing" && <p className="quiet-result">{report?.text ?? "Nothing to commit."}</p>}
        {finished?.status === "failed" && finished.error && !push && <p className="failed">{finished.error}</p>}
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
      </div>
    </li>
  );
}

function AgentMessage({ text, trigger }: { text: string; trigger: Run["trigger"] }) {
  const [open, setOpen] = useState(false);
  const long = text.length > 280;
  return (
    <figure className="agent">
      <figcaption>{trigger === "manual" || trigger === "quiet" ? "Agent response" : triggerText(trigger).replace(/ finished$/, " said")}</figcaption>
      <blockquote className={long && !open ? "clamped" : undefined}>{text}</blockquote>
      {long && (
        <button className="link" onClick={() => setOpen((value) => !value)}>
          {open ? "Show less" : "Show all"}
        </button>
      )}
    </figure>
  );
}

/** The bot's report lists commits (already shown) and what it left out: show only the latter. */
function Leftovers({ text }: { text: string }) {
  const lines = text
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line && !/^[0-9a-f]{7,40}\b/i.test(line) && !/^nothing left/i.test(line));
  if (lines.length === 0) return null;
  return <p className="leftovers">{lines.join(" ")}</p>;
}
