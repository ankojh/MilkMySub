import { useEffect } from "react";
import type { MeterV1 } from "./contracts";
import { known, period } from "./checked";

export function localTime(at: string, timeZone?: string, locale?: string) {
  return new Date(at).toLocaleString(locale, {
    month: "short", day: "numeric", hour: "numeric", minute: "2-digit", timeZone, timeZoneName: "short",
  });
}

export function countdown(ms: number) {
  const days = Math.floor(ms / 86_400_000);
  if (days) return `${days}d ${Math.floor(ms / 3_600_000) % 24}h ${Math.floor(ms / 60_000) % 60}m`;
  const seconds = Math.ceil(ms / 1000);
  const hours = Math.floor(seconds / 3600);
  return [hours > 0 && hours + "h",
    Math.floor(seconds / 60) % 60 + "m", seconds % 60 + "s"].filter(Boolean).join(" ");
}

export function source(field: MeterV1["source"]) {
  const value = known(field);
  return value ? { cli: "CLI", app_server: "App server", status_line: "Status line" }[value] : "Source not reported";
}

function scopeOf(meter: MeterV1) {
  const scope = known(meter.scope);
  if (typeof scope === "object") return "Model group · " + scope.model_group;
  return scope ? { shared: "Shared", workspace: "Workspace", account: "Account" }[scope] : "Scope not reported";
}

function ruleOf(meter: MeterV1) {
  const rule = known(meter.rule);
  return rule && rule !== "unknown" ? { first_use: "First use", fixed: "Fixed", rolling: "Rolling" }[rule]
    : "Reset rule not reported";
}

function staleReason(meter: MeterV1) {
  if (meter.freshness === "fresh") return null;
  if ("unavailable" in meter.freshness) return "Usage unavailable";
  switch (meter.freshness.stale) {
    case "offline": return "Offline. Showing the last reading.";
    case "unverified": return "Check this computer’s clock. The reading time couldn’t be verified.";
    default: return "Stale. No recent reading is available.";
  }
}

const number = new Intl.NumberFormat(undefined, { maximumSignificantDigits: 15 });

/** How it stands in one or two words. The number beside it is the reading. */
function moodOf(used: number, blocked: boolean) {
  return blocked ? "Milked dry" : used < 25 ? "Full udder" : used < 75 ? "Flowing" : "Last drops";
}

export function Usage({ meter, now, refresh, passive, resets }: {
  resets: Map<string, string>;
  meter: MeterV1; now: number; refresh: () => void; passive: boolean;
}) {
  const reset = known(meter.reset_at);
  const seen = known(meter.observed_at);
  const left = reset ? Date.parse(reset) - now : undefined;
  const expired = left !== undefined && left <= 0;
  useEffect(() => {
    // A failed or passive check may publish the same limit again.
    if (expired && reset && resets.get(meter.id) !== reset) {
      resets.set(meter.id, reset);
      refresh();
    }
  }, [expired, reset, refresh, resets, meter.id]);

  const reading = known(meter.reading);
  const usage = reading?.usage;
  const used = usage && "percentage" in usage ? usage.percentage.used : undefined;
  const units = usage && "native" in usage ? usage.native.units : undefined;
  const limit = units && known(units.limit);
  // Mirror refresh/src/view.rs between events, especially for passive sources.
  const maxAge = (passive ? 60 : 10) * 60_000;
  const stale = staleReason(meter) || (seen && now - Date.parse(seen) > maxAge
    ? "Stale. No recent reading is available." : null);
  const blocked = !expired && !stale && (used === 100 || reading?.window === "exhausted");
  const kind = known(meter.period);
  const name = kind === "weekly" ? "Weekly limit" : kind === "monthly" ? "Monthly limit" : period(meter);
  const label = name + " · " + scopeOf(meter);
  const scope = known(meter.scope);
  const appliesTo = typeof scope === "object" ? " for model group " + scope.model_group
    : scope === "account" || scope === "workspace" ? " for this " + scope : "";
  const old = expired || stale;
  const state = blocked ? " exhausted" : old ? " old" : used !== undefined && used >= 75 ? " low" : "";
  return <div className={"usage" + state}>
    <div className="line">
      <h4>{label}</h4>
      {used !== undefined && !old && <em className="mood">{moodOf(used, blocked)}</em>}
    </div>
    <div className="line">
      <strong className="reading">{old && usage && "Last seen · "}
        {used !== undefined ? number.format(used) + "% used" : units
          ? `${units.used} ${units.unit} used · Percentage not reported` : "Usage not reported"}</strong>
      <span className="left">{old ? "Current capacity unknown" : used !== undefined ? number.format(100 - used) + "% remaining"
        : units && limit !== undefined ? Math.max(0, limit - units.used) + " " + units.unit + " remaining"
        : "Remaining capacity not reported"}</span>
    </div>
    {used !== undefined && <div className="meter" role="meter" aria-valuemin={0} aria-valuemax={100} aria-valuenow={used} aria-label={label}
      aria-valuetext={`${old ? "Last seen at " : ""}${used}% used`}><span style={{ width: used + "%" }} /></div>}
    <div role="status">
      {expired ? <strong>◷ Reset pending. {passive ? "Claude Code must supply a new status line reading." : "Waiting for new limits."}</strong>
        : blocked ? <strong className="blocked">⚠ {name} exhausted{appliesTo}. Until it resets, further use isn’t included and may draw on paid credits.</strong>
        : stale && <strong>⚠ {stale}</strong>}
    </div>
    <div className="line">
      {reset ? <span>{expired ? "Reset due" : "Resets"} <time dateTime={reset}>{localTime(reset)}</time></span>
        : <span>Reset time not reported</span>}
      {!expired && left !== undefined && <span role="timer">in {countdown(left)}</span>}
    </div>
    <details>
      <summary>Details · {ruleOf(meter)}</summary>
      <small>{source(meter.source)} · Last supplied {seen ? <time dateTime={seen}>{localTime(seen)}</time> : "at an unknown time"}</small>
      <small>Local time · {Intl.DateTimeFormat().resolvedOptions().timeZone}</small>
    </details>
  </div>;
}
