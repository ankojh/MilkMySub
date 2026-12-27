import { useCallback, useEffect, useState } from "react";
import { known } from "./checked";
import type { ProviderIdV1, SubscriptionsV1 } from "./contracts";
import { onSubscriptions, readSubscriptions, refreshSubscription } from "./desktop";

export type Subscription = SubscriptionsV1["subscriptions"][number];

/** Events can overtake both the initial read and a manual refresh. */
export function useSubscriptions() {
  const [state, setState] = useState<SubscriptionsV1 | null>(null);
  const publish = useCallback((next: SubscriptionsV1) => {
    setState(last => last && last.revision > next.revision ? last : next);
  }, []);
  const refresh = useCallback(async (provider: ProviderIdV1) => {
    publish(await refreshSubscription(provider));
  }, [publish]);
  useEffect(() => {
    let active = true;
    const show = (next: SubscriptionsV1) => {
      if (active) publish(next);
    };
    const listening = onSubscriptions(show).catch(() => undefined);
    readSubscriptions().then(show, () => {});
    return () => {
      active = false;
      void listening.then(unlisten => unlisten?.());
    };
  }, [publish]);
  return { subscriptions: state?.subscriptions ?? [], revision: state?.revision ?? 0, refresh };
}

export function signedIn({ snapshot }: Subscription) {
  return snapshot !== null && known(snapshot.auth) !== "signed_out";
}
