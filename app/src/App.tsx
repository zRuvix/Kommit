import { useCallback, useEffect, useMemo, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { BlobAvatar } from "blob-avatar";
import { api, onAppError, onBotEvents, onBotRunning, onBotsChanged, type Bot, type BotPatch, type Overview } from "./api";
import { Sidebar } from "./Sidebar";
import { BotPage } from "./BotPage";
import { Toasts, type Toast } from "./Toasts";
import { TitleBar } from "./TitleBar";

const CODEX_REVIEW = "Codex needs your OK first: open Codex, type /hooks, and trust the Kommit Stop hook.";

export function App() {
  const [bots, setBots] = useState<Bot[] | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [overview, setOverview] = useState<Overview | null>(null);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [now, setNow] = useState(() => Date.now());

  const toast = useCallback((text: string, tone: Toast["tone"] = "plain") => {
    const id = Math.random();
    setToasts((list) => [...list, { id, text, tone }]);
    window.setTimeout(() => setToasts((list) => list.filter((item) => item.id !== id)), tone === "plain" ? 5000 : 9000);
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

  const current = useMemo(() => bots?.find((bot) => bot.id === selected) ?? null, [bots, selected]);

  return (
    <div className="frame">
      <TitleBar bot={current} now={now} onShared={toast} />
      <div className="shell">
      <Sidebar bots={bots ?? []} selected={selected} now={now} onSelect={setSelected} onAdd={addBot} />
      <main className="main">
        {overview && <SetupNotes overview={overview} />}
        {bots && bots.length === 0 && <Empty onAdd={addBot} />}
        {current && (
          <BotPage
            key={current.id}
            bot={current}
            now={now}
            onChange={(patch) => update(current.id, patch)}
            onRun={() => runNow(current)}
            onRemove={() => remove(current)}
          />
        )}
      </main>
      </div>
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
    <section className="empty">
      <BlobAvatar shape="ghost" color="#7FD8BE" expression="curious" animation="idle.2.4,wink.1.6,question.2" size={150} gaze reaction />
      <h1>Give a repository its own bot</h1>
      <p>
        It commits your changes after Claude Code or Codex finishes a response, with messages that say what changed and
        why.
      </p>
      <button className="button primary" onClick={onAdd}>
        Choose a repository
      </button>
    </section>
  );
}
