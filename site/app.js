(() => {
  "use strict";

  // 1. Theme toggle (light / dark with system default)
  const root = document.documentElement;
  const themeBtn = document.getElementById("theme-toggle");
  const moonIcon = document.getElementById("theme-icon-moon");
  const sunIcon = document.getElementById("theme-icon-sun");

  function effectiveTheme() {
    const explicit = root.getAttribute("data-theme");
    if (explicit === "dark" || explicit === "light") return explicit;
    return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  }

  function syncThemeIcons() {
    const dark = effectiveTheme() === "dark";
    moonIcon?.toggleAttribute("hidden", dark);
    sunIcon?.toggleAttribute("hidden", !dark);
    if (themeBtn) {
      themeBtn.setAttribute("aria-label", dark ? "Switch to light mode" : "Switch to dark mode");
    }
  }

  const savedTheme = (() => {
    try {
      return localStorage.getItem("milkmysub-theme");
    } catch {
      return null;
    }
  })();
  if (savedTheme === "dark" || savedTheme === "light") {
    root.setAttribute("data-theme", savedTheme);
  }
  syncThemeIcons();

  themeBtn?.addEventListener("click", () => {
    const next = effectiveTheme() === "dark" ? "light" : "dark";
    root.setAttribute("data-theme", next);
    try {
      localStorage.setItem("milkmysub-theme", next);
    } catch {
      /* ignore storage errors */
    }
    syncThemeIcons();
  });

  window.matchMedia("(prefers-color-scheme: dark)").addEventListener("change", syncThemeIcons);

  // 2. Mobile menu toggle
  const menuBtn = document.getElementById("menu-toggle");
  const navLinks = document.getElementById("nav-links");

  menuBtn?.addEventListener("click", () => {
    const open = navLinks.classList.toggle("open");
    menuBtn.setAttribute("aria-expanded", String(open));
  });

  navLinks?.querySelectorAll("a").forEach((link) => {
    link.addEventListener("click", () => {
      navLinks.classList.remove("open");
      menuBtn?.setAttribute("aria-expanded", "false");
    });
  });

  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && navLinks?.classList.contains("open")) {
      navLinks.classList.remove("open");
      menuBtn?.setAttribute("aria-expanded", "false");
    }
  });

  // 3. Interactive cow tap/click toggle
  const cow = document.getElementById("hero-cow");
  const stallHint = document.getElementById("stall-hint");
  cow?.addEventListener("click", () => {
    const active = cow.classList.toggle("milking");
    if (stallHint) {
      stallHint.textContent = active ? "Milking! Tap to pause" : "Hover or tap to milk";
    }
  });

  // Only contact GitHub on request. Never guess a release URL before publication.
  const repo = "ankojh/MilkMySub";
  const platforms = [...document.querySelectorAll("[data-asset]")];
  const check = document.getElementById("check-release");
  const status = document.getElementById("release-status");
  const releases = `https://github.com/${repo}/releases`;
  let downloadBase = "";

  function selectAsset(asset) {
    const windows = asset.endsWith(".exe");
    const mac = asset.startsWith("mms-macos");
    for (const button of platforms) {
      button.setAttribute("aria-pressed", String(button.dataset.asset === asset));
    }
    document.getElementById("asset-name").textContent = asset;
    document.getElementById("platform-note").textContent = windows
      ? "Use PowerShell. This executable is unsigned. If Windows blocks it, use the Cargo option below."
      : mac
        ? "Check About This Mac for your chip. Mac builds are ad hoc signed and not notarized. If Gatekeeper blocks the file, build with Cargo below."
        : "Built on Ubuntu 24.04 for x86-64 Linux. On older systems, use Cargo below.";
    document.getElementById("hash-cmd").textContent = windows
      ? `Get-FileHash .\\${asset} -Algorithm SHA256`
      : `${mac ? "shasum -a 256" : "sha256sum"} ${asset}`;
    document.getElementById("run-cmd").textContent = windows
      ? `.\\${asset} --version`
      : `chmod +x ${asset} && ./${asset} --version`;
    if (downloadBase) {
      document.getElementById("binary-link").href = downloadBase + asset;
      document.getElementById("sums-link").href = downloadBase + "SHA256SUMS";
      document.getElementById("release-links").hidden = false;
    }
  }

  const selectedAsset = () => platforms.find((b) => b.getAttribute("aria-pressed") === "true").dataset.asset;
  for (const button of platforms) {
    button.addEventListener("click", () => selectAsset(button.dataset.asset));
  }
  const platform = navigator.userAgentData?.platform || navigator.platform;
  if (/^win/i.test(platform)) selectAsset("mms-windows-x64.exe");
  if (/^linux/i.test(platform) && !/android/i.test(navigator.userAgent)) selectAsset("mms-linux-x64");

  check.hidden = false;
  check.addEventListener("click", async () => {
    check.disabled = true;
    status.textContent = "Checking GitHub Releases…";
    try {
      const response = await fetch(`https://api.github.com/repos/${repo}/releases?per_page=100`, {
        signal: AbortSignal.timeout(10000),
      });
      if (!response.ok) throw new Error("GitHub unavailable");
      const required = [...platforms.map((b) => b.dataset.asset), "SHA256SUMS"];
      const release = (await response.json()).find((r) =>
        !r.draft && !r.prerelease && /^cli-v\d+\.\d+\.\d+$/.test(r.tag_name) &&
        required.every((name) => r.assets.some((a) => a.name === name && a.size > 0))
      );
      if (release) {
        downloadBase = `${releases}/download/${release.tag_name}/`;
        status.textContent = `Found ${release.tag_name}. Choose your computer below to download both files. `;
        check.hidden = true;
        selectAsset(selectedAsset());
      } else {
        status.textContent = "No prebuilt CLI release is available yet. You can build with Cargo or check ";
        check.hidden = true;
        document.getElementById("binary-steps").hidden = true;
        document.getElementById("cargo-fallback").hidden = false;
      }
    } catch {
      status.textContent = "Could not load the release list. Check ";
    } finally {
      const link = document.createElement("a");
      link.href = releases;
      link.textContent = "GitHub Releases ↗";
      status.append(link);
      check.disabled = false;
    }
  });

  // 5. Workday Reset Simulator
  const PRESETS = {
    early: {
      savings: "~1h 15m less waiting",
      normalMeta: "5h clock starts at <strong>08:00</strong> · Hits limit at <strong>11:00</strong> · Stalled until <strong>13:00</strong>",
      earlyMeta: "Pre-work message sent at <strong>06:00</strong> · Resets cleanly at <strong>11:00</strong> before lunch",
      normalSegs: [
        { cls: "bar-working", flex: 180, text: "Working (3h)" },
        { cls: "bar-waiting", flex: 60, text: "Waiting (1h)" },
        { cls: "bar-break", flex: 60, text: "Lunch" },
        { cls: "bar-working", flex: 180, text: "Working (3h)" },
        { cls: "bar-waiting", flex: 60, text: "Waiting" },
      ],
      earlySegs: [
        { cls: "bar-working", flex: 180, text: "Working (3h)" },
        { cls: "bar-working", flex: 60, text: "Fresh window" },
        { cls: "bar-break", flex: 60, text: "Lunch" },
        { cls: "bar-working", flex: 150, text: "Working (2.5h)" },
        { cls: "bar-waiting", flex: 45, text: "Pause" },
        { cls: "bar-working", flex: 45, text: "Wrap-up" },
      ],
      ticks: ["08:00", "10:00", "12:00", "14:00", "17:00"],
    },
    standard: {
      savings: "~1h 15m less waiting",
      normalMeta: "5h clock starts at <strong>09:00</strong> · Hits limit at <strong>12:00</strong> · Stalled until <strong>14:00</strong>",
      earlyMeta: "Pre-work message sent at <strong>07:00</strong> · Resets cleanly at <strong>12:00</strong> during lunch",
      normalSegs: [
        { cls: "bar-working", flex: 180, text: "Working (3h)" },
        { cls: "bar-break", flex: 60, text: "Lunch" },
        { cls: "bar-waiting", flex: 60, text: "Waiting (1h)" },
        { cls: "bar-working", flex: 180, text: "Working (3h)" },
        { cls: "bar-waiting", flex: 60, text: "Waiting" },
      ],
      earlySegs: [
        { cls: "bar-working", flex: 180, text: "Working (3h)" },
        { cls: "bar-break", flex: 60, text: "Lunch & Reset" },
        { cls: "bar-working", flex: 180, text: "Working (3h)" },
        { cls: "bar-waiting", flex: 45, text: "Brief pause" },
        { cls: "bar-working", flex: 75, text: "Working" },
      ],
      ticks: ["09:00", "11:00", "13:00", "15:00", "18:00"],
    },
    late: {
      savings: "~1h 30m less waiting",
      normalMeta: "5h clock starts at <strong>10:00</strong> · Hits limit at <strong>13:00</strong> · Stalled until <strong>15:00</strong>",
      earlyMeta: "Pre-work message sent at <strong>08:00</strong> · Resets cleanly at <strong>13:00</strong> during lunch",
      normalSegs: [
        { cls: "bar-working", flex: 180, text: "Working (3h)" },
        { cls: "bar-break", flex: 60, text: "Lunch" },
        { cls: "bar-waiting", flex: 60, text: "Waiting (1h)" },
        { cls: "bar-working", flex: 180, text: "Working (3h)" },
        { cls: "bar-waiting", flex: 60, text: "Waiting" },
      ],
      earlySegs: [
        { cls: "bar-working", flex: 180, text: "Working (3h)" },
        { cls: "bar-break", flex: 60, text: "Lunch & Reset" },
        { cls: "bar-working", flex: 180, text: "Working (3h)" },
        { cls: "bar-waiting", flex: 30, text: "Pause" },
        { cls: "bar-working", flex: 90, text: "Working (1.5h)" },
      ],
      ticks: ["10:00", "12:00", "14:00", "16:00", "19:00"],
    },
  };

  function renderSegments(container, segs) {
    if (!container) return;
    container.innerHTML = segs
      .map(
        (seg) =>
          `<div class="bar-seg ${seg.cls}" style="flex-grow:${seg.flex}" title="${seg.text}">${seg.text}</div>`
      )
      .join("");
  }

  function applyPreset(name) {
    const preset = PRESETS[name];
    if (!preset) return;
    const savingsEl = document.getElementById("sim-savings");
    const normalMeta = document.getElementById("sim-normal-meta");
    const earlyMeta = document.getElementById("sim-early-meta");
    const ticksEl = document.getElementById("sim-ticks");

    if (savingsEl) savingsEl.innerHTML = `<span>MilkMySub saves</span><strong>${preset.savings}</strong>`;
    if (normalMeta) normalMeta.innerHTML = preset.normalMeta;
    if (earlyMeta) earlyMeta.innerHTML = preset.earlyMeta;
    renderSegments(document.getElementById("sim-normal-bar"), preset.normalSegs);
    renderSegments(document.getElementById("sim-early-bar"), preset.earlySegs);
    if (ticksEl) ticksEl.innerHTML = preset.ticks.map((t) => `<span>${t}</span>`).join("");

    document.querySelectorAll("[data-preset]").forEach((btn) => {
      btn.setAttribute("aria-pressed", String(btn.getAttribute("data-preset") === name));
    });
  }

  document.querySelectorAll("[data-preset]").forEach((btn) => {
    btn.addEventListener("click", () => applyPreset(btn.getAttribute("data-preset")));
  });

  // 6. Screenshot Showcase Tabs
  const SHOTS = {
    overview: {
      src: "./assets/overview.png",
      alt: "MilkMySub Overview screen showing Codex 5-hour and weekly usage meters",
      caption:
        "<strong>Overview:</strong> Every 5-hour and weekly limit in one view, complete with reset countdowns, status moods (<em>Full udder</em> to <em>Milked dry</em>), and <strong>While you wait</strong> suggestions when another connected subscription has confirmed headroom.",
    },
    schedule: {
      src: "./assets/schedule.png",
      alt: "MilkMySub Schedule screen comparing waiting time with and without an early first request",
      caption:
        "<strong>Schedule:</strong> Enter your work hours, breaks, and reserve to preview how an early first prompt cuts mid-day waiting time before enabling automatic sending or setting a gentle reminder.",
    },
  };

  document.querySelectorAll("[data-shot]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const key = btn.getAttribute("data-shot");
      const shot = SHOTS[key];
      if (!shot) return;
      const img = document.getElementById("showcase-img");
      const cap = document.getElementById("showcase-caption-text");
      if (img) {
        img.src = shot.src;
        img.alt = shot.alt;
      }
      if (cap) cap.innerHTML = shot.caption;
      document.querySelectorAll("[data-shot]").forEach((b) => {
        b.setAttribute("aria-selected", String(b === btn));
      });
    });
  });

  // 7. Interactive Terminal Tabs
  document.querySelectorAll("[data-term]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const key = btn.getAttribute("data-term");
      document.querySelectorAll("[data-term]").forEach((b) => {
        b.setAttribute("aria-selected", String(b === btn));
      });
      ["tui", "status", "schedule", "milk"].forEach((id) => {
        const panel = document.getElementById(`term-${id}`);
        if (panel) panel.hidden = id !== key;
      });
    });
  });

  // 8. Copy-to-clipboard buttons
  document.querySelectorAll("[data-copy-target]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const targetId = btn.getAttribute("data-copy-target");
      const target = targetId ? document.getElementById(targetId) : null;
      const text = target?.textContent?.trim();
      if (!text) return;

      const prev = btn.textContent;
      try {
        await navigator.clipboard.writeText(text);
        btn.textContent = "Copied!";
        btn.classList.add("copied");
      } catch {
        // Fallback selection
        const range = document.createRange();
        range.selectNodeContents(target);
        const sel = window.getSelection();
        sel?.removeAllRanges();
        sel?.addRange(range);
        btn.textContent = "Selected";
      }

      setTimeout(() => {
        btn.textContent = prev;
        btn.classList.remove("copied");
      }, 1800);
    });
  });
})();
