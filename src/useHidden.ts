import { useState } from "react";

/** What the user has hidden in Overview. `unsaved` says that it holds only until the page closes. */
export function useHidden(name: string) {
  const key = "overview.hidden." + name;
  const [hidden, setHidden] = useState(() => {
    try { return localStorage.getItem(key) === "yes"; } catch { return false; }
  });
  const [unsaved, setUnsaved] = useState(false);
  function toggle() {
    setHidden(!hidden);
    try {
      if (hidden) localStorage.removeItem(key);
      else localStorage.setItem(key, "yes");
      setUnsaved(false);
    } catch {
      setUnsaved(true);
    }
  }
  return { hidden, unsaved, toggle };
}
