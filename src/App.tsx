import { useEffect, useState } from "react";
import { onFocus, readStorageProblem, readVersion, type StorageProblem } from "./desktop";
import { Claude } from "./Claude";
import { Codex } from "./Codex";
import { OpenCode } from "./OpenCode";
import mark from "./mark.svg";

const pages = [
  ["Overview", "No subscriptions connected", "Usage and reset times will appear here once you connect a provider. You can explore the app without signing in."],
  ["Schedule", "No schedule set", "No automatic requests are enabled. Opening this app won’t use your allowance."],
  ["Activity", "No activity yet", "There are no subscription checks or scheduled requests to show."],
  ["Settings", "No providers connected", "MilkMySub reads a provider only after you check it here. Until you close the app, it then reads Codex again every five minutes while this window is visible, and all checked providers when your computer wakes up."],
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
  const [[title, heading, description], setPage] = useState(currentPage);
  useEffect(() => {
    const navigate = () => setPage(currentPage());
    window.addEventListener("hashchange", navigate);
    return () => window.removeEventListener("hashchange", navigate);
  }, []);

  return <>
    <header><img src={mark} alt="" width="32" />MilkMySub</header>
    <nav aria-label="Main">
      {pages.map(([name]) => <a key={name} href={"#" + name.toLowerCase()}
        aria-current={title === name ? "page" : undefined}>{name}</a>)}
    </nav>
    <StorageNotice />
    <main aria-live="polite">
      <h1>{title}</h1>
      <section>
        <svg width="72" height="56" viewBox="0 0 72 56" fill="none" aria-hidden="true">
          {[0, 1, 2].map(i => <rect key={i} x={12 + i * 8} y={3 + i * 8}
            width="40" height="32" rx="8" fill="#e0f6e9" stroke="currentColor" strokeWidth="2" />)}
          <path d="M38 31h20M38 39h12" stroke="currentColor" strokeWidth="3" strokeLinecap="round" />
        </svg>
        <h2>{heading}</h2>
        <p>{description}</p>
        {title === "Overview" && <a href="#settings">Provider settings →</a>}
      </section>
      {title === "Settings" && <><Codex /><Claude /><OpenCode /></>}
    </main>
    <footer><Version /></footer>
  </>;
}
