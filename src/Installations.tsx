import { useEffect, useId, useRef, useState } from "react";
import type { InstallationsV1, ProviderIdV1, UnusableV1 } from "./contracts";
import { chooseInstallation, locateInstallation, readInstallations } from "./desktop";

function refusal(name: string, reason: UnusableV1 | null) {
  return reason === "missing" ? `That file isn’t there any more, or isn’t a program. Choose another one.`
    : reason === "unsafe_location" ? `Other programs can change that folder, or it belongs to a project, so MilkMySub doesn’t run ${name} from there.`
    : reason === null ? "That didn’t work. Try again."
    : `That file can’t be run as ${name}.`;
}

/** The installed copies of one CLI, and a way to point to another one. */
export function Installations({ id, name, needed, version, chosen }: {
  id: ProviderIdV1;
  name: string;
  /** The user must choose before anything can be read. */
  needed: boolean;
  /** Changes when the list may have changed. */
  version: unknown;
  chosen: (saved: boolean) => void;
}) {
  const [toggled, setToggled] = useState<boolean | null>(null);
  const [list, setList] = useState<InstallationsV1 | "failed" | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [located, setLocated] = useState(0);
  const busy = useRef(false);
  const found = useRef<HTMLDivElement>(null);
  const key = useId();
  const open = toggled ?? needed;

  useEffect(() => {
    if (!open) return;
    let active = true;
    readInstallations(id).then(value => active && setList(value), () => active && setList("failed"));
    return () => { active = false; };
  }, [open, id, version, located]);
  useEffect(() => {
    // After the picker, lead to what it added.
    if (located) found.current?.focus();
  }, [located]);

  function act(work: Promise<void>) {
    busy.current = true;
    setMessage(null);
    work.catch((reason: UnusableV1 | null) => setMessage(refusal(name, reason)))
      .finally(() => { busy.current = false; });
  }
  const use = (installation: string) => busy.current || act(chooseInstallation(id, installation).then(chosen));
  const locate = () => busy.current || act(locateInstallation(id).then(picked => {
    if (picked) setLocated(count => count + 1);
  }));

  return <div className="installations">
    <button type="button" className="link" aria-expanded={open} aria-controls={key}
      onClick={() => setToggled(!open)}>Choose which {name} to use</button>
    <div id={key} hidden={!open} ref={found} tabIndex={-1} role="group" aria-label={`Installed copies of ${name}`}>
      {open && <>
        {list === null ? <p>Looking for {name}…</p>
          : list === "failed" ? <p>The list couldn’t be read. Close and open it to try again.</p>
          : !list.length ? <p>No {name} was found on this computer.</p>
          : <ul>{list.map(({ id: installation, resolved, status, version, in_use }) => <li key={installation}>
            <code id={key + installation}>{resolved}</code>
            <span>{version && `Version ${version}. `}{in_use ? "In use" : typeof status === "object"
              ? status.broken === "node_missing" ? "Needs Node.js" : "Can’t be run"
              : status === "needs_confirmation" && "Not in a folder that MilkMySub knows. Use it only if you installed it there."}</span>
            {!in_use && typeof status === "string" && <button type="button" className="quiet"
              aria-describedby={key + installation} onClick={() => use(installation)}>Use this one</button>}
          </li>)}</ul>}
        {message && <p role="alert">{message}</p>}
        <button type="button" className="quiet" onClick={locate}>Find {name} on this computer…</button>
      </>}
    </div>
  </div>;
}
