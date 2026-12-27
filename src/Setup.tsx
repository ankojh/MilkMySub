import { useEffect, useState } from "react";
import { Claude } from "./Claude";
import { Codex } from "./Codex";
import type { ProviderIdV1, SetupStateV1 } from "./contracts";
import { readSetup } from "./desktop";
import { Milking } from "./Milking";
import { OpenCode } from "./OpenCode";
import { signedIn, useSubscriptions } from "./useSubscriptions";

/** All three providers. Each checks on its own, so a slow CLI holds up only its own card. */
export function Providers() {
  const [connections, setConnections] = useState<SetupStateV1["connections"] | "unknown" | null>(null);
  useEffect(() => {
    let active = true;
    readSetup().then(setup => active && setConnections(setup.connections),
      () => active && setConnections("unknown"));
    return () => { active = false; };
  }, []);
  if (!connections) return null;
  // Without storage nobody knows what the user disconnected, so nothing is read before they ask.
  const connected = (provider: ProviderIdV1) => connections === "unknown" ? false
    : connections.find(connection => connection.provider === provider)?.connected ?? null;
  return <div className="herd">
    <Codex connected={connected("codex")} />
    <Claude connected={connected("claude_code")} />
    <OpenCode connected={connected("open_code")} />
  </div>;
}

/** The first run. The user can leave it at any time. */
export function Setup({ finish }: { finish: () => void }) {
  const any = useSubscriptions().subscriptions.some(signedIn);
  return <>
    <section className="intro">
      <div className="stall"><Milking close /></div>
      <div>
      <h2>Connect your subscriptions</h2>
      <p>MilkMySub looks for Codex, Claude Code and OpenCode on this computer and uses the sign-in they already have. It sends no message and never asks for a password or key.</p>
      <p>Automatic starts are off. Automatic sending isn’t available yet.</p>
      </div>
    </section>
    <Providers />
    <section className="finish" aria-label="Finish setup">
      <p>{any ? "You can connect more, or disconnect, in Settings at any time." : "You can explore the app without a subscription and connect one later in Settings."}</p>
      <button type="button" onClick={finish}>{any ? "Go to Overview" : "Skip for now"}</button>
    </section>
  </>;
}
