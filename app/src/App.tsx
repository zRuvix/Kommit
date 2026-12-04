import { useCallback, useEffect, useMemo, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { BlobAvatar } from "blob-avatar";
import { Folder } from "reicon-react";
import { api, onAppError, onBotEvents, onBotRunning, onBotsChanged, type Bot, type BotPatch, type Overview } from "./api";
import { Sidebar } from "./Sidebar";
import { TitleBar } from "./TitleBar";
import { BotSheet } from "./BotSheet";
import { Timeline } from "./Timeline";
import { Toasts, type Toast } from "./Toasts";
import { summaryOf } from "./mood";

const CODEX_REVIEW = "Codex needs your OK first: open Codex, type /hooks, and trust the Kommit Stop hook.";

export function App() {
  const [bots, setBots] = useState<Bot[] | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [overview, setOverview] = useState<Overview | null>(null);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [now, setNow] = useState(() => Date.now());
  const [collapsed, setCollapsed] = useState(() => localStorage.getItem("sidebar") === "collapsed");
  const [sheet, setSheet] = useState(false);
  /** Bumped on each refresh; the blobs hop in a wave when it changes. */
  const [wave, setWave] = useState(0);
  const [refreshing, setRefreshing] = useState(false);

  const toast = useCallback((text: string, tone: Toast["tone"] = "plain") => {
    const id = Math.random();
    setToasts((list) => [...list, { id, text, tone }]);
    window.setTimeout(() => setToasts((list) => list.filter((item) => item.id !== id)), tone === "plain" ? 4500 : 9000);
  }, []);

  const reload = useCallback(async () => {
    try {
      const list = await api.listBots();
      setBots(list);
      setSelected((current) => (current && list.some((bot) => bot.id === current) ? current : (list[0]?.id ?? null)));
    } catch (error) {
      toast(String(error), "bad");
    }
  }, [toast]);

  useEffect(() => {
    reload();
    api.overview().then(setOverview, (error) => toast(String(error), "bad"));
    const ticker = window.setInterval(() => setNow(Date.now()), 20_000);
    const subscriptions = [
      onBotEvents((id, events) => {
        setNow(Date.now());
        setBots((list) => list?.map((bot) => (bot.id === id ? { ...bot, events: [...bot.events, ...events].slice(-600) } : bot)) ?? list);
      }),
      onBotRunning((id, running) => setBots((list) => list?.map((bot) => (bot.id === id ? { ...bot, running } : bot)) ?? list)),
      onBotsChanged(reload),
      onAppError((message) => toast(message, "bad")),
    ];
    return () => {
      window.clearInterval(ticker);
      subscriptions.forEach((subscription) => subscription.then((unlisten) => unlisten()));
    };
  }, [reload, toast]);

  useEffect(() => localStorage.setItem("sidebar", collapsed ? "collapsed" : "open"), [collapsed]);

  const refresh = async () => {
    if (refreshing) return;
    setRefreshing(true);
    setWave((value) => value + 1);
    const started = Date.now();
    await Promise.all([reload(), api.overview().then(setOverview, () => undefined)]);
    setNow(Date.now());
    // Let the wave finish even when the reload is instant.
    window.setTimeout(() => setRefreshing(false), Math.max(0, 1100 - (Date.now() - started)));
  };

  const replace = (bot: Bot) => setBots((list) => list?.map((other) => (other.id === bot.id ? bot : other)) ?? list);

  const addBot = async () => {
    const dir = await open({ directory: true, title: "Choose a Git repository for the new bot" });
    if (typeof dir !== "string") return;
    try {
      const { bot, codex_review } = await api.addBot(dir);
      setBots((list) => [...(list ?? []), bot]);
      setSelected(bot.id);
      toast(`${bot.name} is watching ${bot.repo}`);
      if (codex_review) toast(CODEX_REVIEW, "warn");
      api.overview().then(setOverview);
    } catch (error) {
      toast(String(error), "bad");
    }
  };

  const update = async (id: string, patch: BotPatch) => {
    try {
      const { bot, codex_review } = await api.updateBot(id, patch);
      replace(bot);
      if (codex_review) toast(CODEX_REVIEW, "warn");
    } catch (error) {
      toast(String(error), "bad");
    }
  };

  const remove = async (bot: Bot) => {
    try {
      await api.removeBot(bot.id);
      setSheet(false);
      toast(`Removed ${bot.name}. Its hooks are gone; its log stays in Kommit's folder.`);
      await reload();
    } catch (error) {
      toast(String(error), "bad");
    }
  };

  const runNow = async (bot: Bot) => {
    try {
      replace({ ...bot, running: true });
      await api.runBot(bot.id);
    } catch (error) {
      toast(String(error), "bad");
    }
  };

  const share = async (bot: Bot) => {
    const summary = summaryOf(bot);
    if (!summary) return toast(`${bot.name} hasn't committed anything yet.`);
    try {
      await navigator.clipboard.writeText(summary);
      toast("Copied the latest run. Paste it anywhere.");
    } catch {
      toast("Couldn't reach the clipboard. Try again.", "bad");
    }
  };

  const current = useMemo(() => bots?.find((bot) => bot.id === selected) ?? null, [bots, selected]);

  return (
    <div className={`frame${collapsed ? " collapsed" : ""}${current && sheet ? " inspecting" : ""}`}>
      <Sidebar
        bots={bots ?? []}
        selected={selected}
        now={now}
        collapsed={collapsed}
        wave={wave}
        refreshing={refreshing}
        onSelect={(id) => {
          setSelected(id);
        }}
        onAdd={addBot}
        onRefresh={refresh}
        onToggle={() => setCollapsed((value) => !value)}
      />
      <section className="stage">
        <TitleBar bot={current} now={now} spinning={refreshing} sheetOpen={sheet} onToggleSheet={() => setSheet((value) => !value)} />
        {overview && <SetupNotes overview={overview} />}
        {bots && bots.length === 0 && <Empty onAdd={addBot} />}
        {current && (
          <div className="stage-scroll" key={`${current.id}-${wave}`} style={{ ["--bot" as string]: current.look.color }}>
            <Timeline bot={current} now={now} />
          </div>
        )}
      </section>
      <aside className="inspector" aria-hidden={!(current && sheet)}>
        {current && sheet && (
          <BotSheet
            key={current.id}
            bot={current}
            onChange={(patch) => update(current.id, patch)}
            onRun={() => runNow(current)}
            onShare={() => share(current)}
            onRemove={() => remove(current)}
            onClose={() => setSheet(false)}
          />
        )}
      </aside>
      <Toasts toasts={toasts} />
    </div>
  );
}

function SetupNotes({ overview }: { overview: Overview }) {
  if (!overview.cli) {
    return (
      <p className="note note-bad">
        Hooks run the <code>kommit</code> command, and it isn't installed. In the Kommit source folder, run{" "}
        <code>cargo install --path crates/kommit-cli</code>.
      </p>
    );
  }
  if (overview.problem) {
    return (
      <p className="note note-warn">
        Bots need a model to write commit messages. {overview.problem} Settings live in <code>{overview.config_path}</code>.
      </p>
    );
  }
  return null;
}

function Empty({ onAdd }: { onAdd: () => void }) {
  return (
    <div className="empty">
      <BlobAvatar shape="ghost" color="#7FD8BE" expression="curious" animation="idle.2.4,wink.1.6,question.2" size={150} gaze reaction />
      <h1>Give a repository its own bot</h1>
      <p>It commits your changes after Claude Code or Codex finishes a response, with messages that say what changed and why.</p>
      <button className="pill-button strong" onClick={onAdd}>
        <Folder weight="Filled" size={18} />
        Choose a repository
      </button>
    </div>
  );
}
