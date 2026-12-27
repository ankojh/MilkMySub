import { Activity } from "./Activity";
import { DesktopControls } from "./DesktopControls";
import { useEffect, useRef, useState } from "react";
import { finishSetup, onFocus, readSetup, readStorageProblem, readVersion, type StorageProblem } from "./desktop";
import { Milking } from "./Milking";
import { Notices } from "./Notices";
import { Overview } from "./Overview";
import { Queue, QueueSettings } from "./Queue";
import { History, Reminders, Report } from "./Reminders";
import { Schedules } from "./Schedule";
import { Providers, Setup } from "./Setup";

const pages = [
  ["Overview", "Squeeze every drop you already pay for.", "No subscriptions connected", "Usage and reset times appear here once you connect a provider. You can explore the app without signing in."],
  ["Schedule", "The early hand gets the fresh milk.", "No schedule set", "Connect a provider first. Then you can plan its requests here. Opening this app won’t use your allowance."],
  ["Activity", "Who got milked, when, and how it went.", "No activity yet", "Planned requests appear here with their time and result, and with the reason if one didn’t run."],
  ["Settings", "Keep the barn tidy.", "Providers", "MilkMySub reads the providers that are connected here when it opens and when your computer wakes up. While this window is visible, it also reads Codex every five minutes. It never signs you in or out."],
];

function currentPage() {
  return pages.find(([name]) => location.hash === "#" + name.toLowerCase()) ?? pages[0];
}

function Version() {
  const [version, setVersion] = useState<string | null>();
  useEffect(() => {
    let active = true;
    function refresh() {
      readVersion().then(
        value => active && setVersion(value),
        () => active && setVersion(null),
      );
    }
    refresh();
    const stop = onFocus(refresh).catch(() => undefined);
    return () => {
      active = false;
      void stop.then(unlisten => unlisten?.());
    };
  }, []);
  return <span role="status">{version === undefined ? "Reading version…" :
    version === null ? "Version unavailable. Reopen the app to retry." : "v" + version}</span>;
}

const storageHelp: Record<StorageProblem | "unknown", [reason: string, recovery: string]> = {
  newer_version: ["Your data was saved by a newer version of MilkMySub.", "Update MilkMySub, then reopen it."],
  locked: ["Another program is using MilkMySub’s data.", "Close other copies of MilkMySub, then reopen it."],
  disk_full: ["There isn’t enough free disk space.", "Free some space, then reopen MilkMySub."],
  damaged: ["The data file can’t be read.", "Keep the file. Restore it from a backup if you have one, then reopen MilkMySub."],
  inaccessible: ["MilkMySub can’t open its data folder.", "Check that your user account can write to the application data folder, then reopen MilkMySub."],
  unknown: ["MilkMySub couldn’t check its data.", "Reopen MilkMySub to try again."],
};

function StorageNotice() {
  const [problem, setProblem] = useState<keyof typeof storageHelp | null>(null);
  useEffect(() => {
    let active = true;
    readStorageProblem().then(
      value => active && setProblem(value),
      () => active && setProblem("unknown"),
    );
    return () => { active = false; };
  }, []);
  if (!problem) return null;
  const [reason, recovery] = storageHelp[problem];
  return <div role="alert" className="notice">
    <strong>Automatic requests are blocked</strong>
    <p>{reason} {recovery} Your data hasn’t been deleted or replaced.</p>
  </div>;
}

export function App() {
  const [[title, motto, heading, description], setPage] = useState(currentPage);
  /** Null until it is known, so that setup never flashes. */
  const [finished, setFinished] = useState<boolean | null>(null);
  const [unsaved, setUnsaved] = useState(false);
  // Keep reset checks deduplicated across page changes.
  const [resets] = useState(() => new Map<string, string>());
  const top = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    const navigate = () => setPage(currentPage());
    window.addEventListener("hashchange", navigate);
    let active = true;
    // Without storage the notice above explains what to do.
    readSetup().then(setup => active && setFinished(setup.finished), () => active && setFinished(true));
    return () => {
      active = false;
      window.removeEventListener("hashchange", navigate);
    };
  }, []);
  function finish() {
    setFinished(true);
    // The button is gone, so keyboard users continue at the top.
    top.current?.focus();
    finishSetup().then(saved => setUnsaved(!saved), () => setUnsaved(true));
  }

  const intro = title === "Settings" ? <section className="lead">
    <h2>{heading}</h2>
    <p>{description}</p>
  </section> : <section className="intro">
    <div className="stall"><Milking close /></div>
    <div>
      <h2>{heading}</h2>
      <p>{description}</p>
      {title !== "Activity" && <a href="#settings">Provider settings →</a>}
    </div>
  </section>;
  const controls = <DesktopControls page={title} />;
  return <>
    <div className="side">
      <header><span className="mark"><Milking /></span>MilkMySub</header>
      <nav aria-label="Main">
        {pages.map(([name]) => <a key={name} href={"#" + name.toLowerCase()}
          aria-current={title === name ? "page" : undefined}>{name}</a>)}
      </nav>
      <footer><Version /></footer>
    </div>
    <div className="page">
    <StorageNotice />
    <Notices />
    <main>
      <div className="banner">
        <h1 ref={top} tabIndex={-1} aria-live="polite">{title}</h1>
        <p>{motto}</p>
      </div>
      {unsaved && <p role="alert">This couldn’t be saved, so setup opens again next time.</p>}
      {title === "Schedule" ? <Schedules empty={intro} /> : title === "Activity" ? <Activity empty={intro} /> : title !== "Overview" ? intro : finished === null ? null
        : finished ? <Overview resets={resets} empty={intro} /> : <Setup finish={finish} />}
      {title === "Settings" ? <>
        <Providers />
        <div className="barn">
          <div>{controls}<History /><Report /></div>
          <div><Reminders /></div>
          <div><QueueSettings /></div>
        </div>
      </> : controls}
      {title === "Schedule" && <Queue />}
    </main>
    </div>
  </>;
}
