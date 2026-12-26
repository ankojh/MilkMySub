import { useEffect, useState } from "react";
import { desktopControl, onDesktopStatus, quit, type DesktopAction, type DesktopStatus } from "./desktop";

/** One state for the tray and every page. Only the schedule page and the settings can change it. */
export function DesktopControls({ page }: { page: string }) {
  const [state, setState] = useState<DesktopStatus>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(false);
  function update(next: DesktopStatus) {
    setState(old => old && old.revision > next.revision ? old : next);
  }
  useEffect(() => {
    let live = true;
    const stop = onDesktopStatus(update).catch(() => undefined);
    void stop.then(() => desktopControl()).then(value => live && update(value), () => live && setError(true));
    return () => {
      live = false;
      void stop.then(unlisten => unlisten?.());
    };
  }, []);

  async function change(action: DesktopAction) {
    if (busy) return;
    setBusy(true);
    setError(false);
    try { update(await desktopControl(action)); }
    catch { setError(true); }
    finally { setBusy(false); }
  }

  const warning = state && !state.saved && <p role="alert">Scheduling is paused for this session only. Check storage and save the pause again before quitting.</p>;
  const pause = state && <>
    <p role="status">{state.paused ? "Scheduling paused." : "Scheduling resumed."} Automatic sending isn’t available yet. Subscription checks continue.</p>
    <div className="actions">
      <button aria-disabled={busy} onClick={() => change(state.paused ? "resume" : "pause")}>{state.paused ? "Resume" : "Pause"}</button>
      {!state.saved && <button aria-disabled={busy} onClick={() => change("pause")}>Save pause again</button>}
    </div>
  </>;
  const failed = (error || state?.failed) && <p role="alert">Couldn’t confirm the desktop setting. Check system permissions and try again.</p>;
  if (page === "Schedule") return <section className="desktop" aria-label="All schedules">
    <h2>All schedules</h2>
    {warning}{pause}{failed}
    <p>While paused, nothing is sent, whatever a schedule says. Switching a schedule on doesn’t resume.</p>
  </section>;
  if (page !== "Settings") return warning;
  return <section className="desktop" aria-label="Desktop controls">
    <h2>Desktop controls</h2>
    {warning}
    {pause}
    {state && <>
      {state.login === null ? <p>Login startup status unavailable. Check your system’s login settings.</p> :
        <label><input type="checkbox" disabled={busy} checked={state.login}
          onChange={e => change({ login: e.target.checked })} /> Start at login</label>}
      {state.can_hide ? <>
        <label><input type="checkbox" disabled={busy} checked={state.close_to_tray}
          onChange={e => change({ close_to_tray: e.target.checked })} /> Close to tray</label>
        <p>When enabled, closing hides the window. Choose Open in the tray or launch MilkMySub again to bring it back. Otherwise closing quits.</p>
      </> : <p>Close to tray is unavailable because the tray may be hidden. Closing quits the app.</p>}
    </>}
    {failed}
    <p>Quit stops scheduling and checks. It leaves your CLI accounts signed in. To sign out, use the CLI.</p>
    <button className="quiet" onClick={() => void quit().catch(() => setError(true))}>Quit MilkMySub</button>
  </section>;
}
