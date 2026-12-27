import { Activity } from "./Activity";
import { DesktopControls } from "./DesktopControls";
import { useEffect, useRef, useState } from "react";
import { finishSetup, onFocus, readSetup, readStorageProblem, readVersion, type StorageProblem } from "./desktop";
import { Notices } from "./Notices";
import { Overview } from "./Overview";
import { Queue, QueueSettings } from "./Queue";
import { History, Reminders, Report } from "./Reminders";
import { Schedules } from "./Schedule";
import { Providers, Setup } from "./Setup";
import mark from "./mark.svg";

const pages = [
  ["Overview", "No subscriptions connected", "Usage and reset times appear here once you connect a provider. You can explore the app without signing in."],
  ["Schedule", "No schedule set", "Connect a provider first. Then you can plan its requests here. Opening this app won’t use your allowance."],
  ["Activity", "No activity yet", "Planned requests appear here with their time and result, and with the reason if one didn’t run."],
  ["Settings", "Providers", "MilkMySub reads the providers that are connected here when it opens and when your computer wakes up. While this window is visible, it also reads Codex every five minutes. It never signs you in or out."],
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

const art = <svg width="72" height="56" viewBox="0 0 72 56" fill="none" aria-hidden="true">
  {[0, 1, 2].map(i => <rect key={i} x={12 + i * 8} y={3 + i * 8}
    width="40" height="32" rx="8" fill="#e0f6e9" stroke="currentColor" strokeWidth="2" />)}
  <path d="M38 31h20M38 39h12" stroke="currentColor" strokeWidth="3" strokeLinecap="round" />
</svg>;

export function App() {
  const [[title, heading, description], setPage] = useState(currentPage);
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

  const intro = <section className="intro">
    {title !== "Settings" && art}
    <h2>{heading}</h2>
    <p>{description}</p>
    {(title === "Overview" || title === "Schedule") && <a href="#settings">Provider settings →</a>}
  </section>;
  return <>
    <header><img src={mark} alt="" width="32" />MilkMySub</header>
    <nav aria-label="Main">
      {pages.map(([name]) => <a key={name} href={"#" + name.toLowerCase()}
        aria-current={title === name ? "page" : undefined}>{name}</a>)}
    </nav>
    <StorageNotice />
    <Notices />
    <main>
      <h1 ref={top} tabIndex={-1} aria-live="polite">{title}</h1>
      {unsaved && <p role="alert">This couldn’t be saved, so setup opens again next time.</p>}
      {title === "Schedule" ? <Schedules empty={intro} /> : title === "Activity" ? <Activity empty={intro} /> : title !== "Overview" ? intro : finished === null ? null
        : finished ? <Overview resets={resets} empty={intro} /> : <Setup finish={finish} />}
      <DesktopControls page={title} />
      {title === "Schedule" && <Queue />}
      {title === "Settings" && <><Providers /><QueueSettings /><Reminders /><History /><Report /></>}
    </main>
    <footer><Version /></footer>
  </>;
}
