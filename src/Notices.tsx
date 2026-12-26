import { useEffect, useRef, useState } from "react";
import { known } from "./checked";
import type { NoticesV1 } from "./contracts";
import { dismissNotice, onFocus, onNotices, readNotices } from "./desktop";
import { names } from "./names";
import { At } from "./SchedulePreview";

/** Reminders inside the app, on every page. They need no permission of the system. */
export function Notices() {
  const [notices, setNotices] = useState<NoticesV1>([]);
  const turn = useRef(0);
  useEffect(() => {
    const look = () => {
      const mine = ++turn.current;
      readNotices().then(next => mine === turn.current && setNotices(next), () => {});
    };
    const stops = [onNotices(look), onFocus(look)].map(stop => stop.catch(() => undefined));
    void Promise.all(stops).then(look);
    return () => {
      turn.current++;
      stops.forEach(stop => void stop.then(unlisten => unlisten?.()));
    };
  }, []);
  function dismiss(number: number) {
    const mine = ++turn.current;
    dismissNotice(number).then(next => mine === turn.current && setNotices(next), () => {});
  }
  return <div role="status" aria-label="Reminders">
    {notices.map(({ number, provider, label, zone, at, text, instead, handed }) => <div key={number} className="notice">
      <strong>{text}</strong>
      <p>{instead}</p>
      <p><small>{names[provider]}, {known(label) ?? "account name not reported"}. <At moment={at} /> in {zone}.
        {!handed && " Your system didn’t take this as a notification, so it’s only shown here."}</small></p>
      <button className="quiet" aria-label={`Dismiss: ${text}`} onClick={() => dismiss(number)}>Dismiss</button>
    </div>)}
  </div>;
}
