import { useEffect, useState } from "react";
import { known } from "./checked";
import type { SubscriptionsV1 } from "./contracts";
import { onSubscriptions, readSubscriptions } from "./desktop";

export type Subscription = SubscriptionsV1["subscriptions"][number];

/** Everything that is known about the connected providers, kept up to date. */
export function useSubscriptions(): Subscription[] {
  const [state, setState] = useState<SubscriptionsV1 | null>(null);
  useEffect(() => {
    let active = true;
    const show = (next: SubscriptionsV1) => {
      if (active) setState(last => last && last.revision > next.revision ? last : next);
    };
    const listening = onSubscriptions(show).catch(() => undefined);
    readSubscriptions().then(show, () => {});
    return () => {
      active = false;
      void listening.then(unlisten => unlisten?.());
    };
  }, []);
  return state?.subscriptions ?? [];
}

export function signedIn({ snapshot }: Subscription) {
  return snapshot !== null && known(snapshot.auth) !== "signed_out";
}
