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
    if (moonIcon) moonIcon.hidden = dark;
    if (sunIcon) sunIcon.hidden = !dark;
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

  // 4. OS detection for smart download highlighting & checksum default
  function detectPlatform() {
    const ua = navigator.userAgent || "";
    const plat = (navigator.userAgentData?.platform || navigator.platform || "").toLowerCase();
    if (/win/i.test(plat) || /windows/i.test(ua)) {
      return { key: "windows", label: "Download for Windows", pkg: "x64-setup.exe", hashOs: "win" };
    }
    if (/mac/i.test(plat) || /mac os x/i.test(ua)) {
      // Modern Safari/Chrome on Apple Silicon rarely exposes arm64 directly; default to Apple Silicon
      return { key: "mac-arm", label: "Download for macOS", pkg: "aarch64.dmg / x64.dmg", hashOs: "mac" };
    }
    if (/linux/i.test(plat) || /linux/i.test(ua)) {
      const isDeb = /ubuntu|debian/i.test(ua);
      return {
        key: isDeb ? "linux-deb" : "linux-appimage",
        label: "Download for Linux",
        pkg: isDeb ? "amd64.deb" : "amd64.AppImage",
        hashOs: "linux",
      };
    }
    return null;
  }

  const detected = detectPlatform();
  if (detected) {
    const heroLabel = document.getElementById("hero-dl-label");
    const heroHint = document.getElementById("hero-os-hint");
    if (heroLabel) heroLabel.textContent = detected.label;
    if (heroHint) {
      heroHint.innerHTML = `Recommended package: <strong>${detected.pkg}</strong> · Also available for macOS, Windows, Linux &amp; <code>mms</code> CLI.`;
    }
    const card = document.querySelector(`.dl-card[data-os="${detected.key}"]`);
    if (card) {
      card.classList.add("is-detected");
      const badge = card.querySelector(".dl-badge");
      if (badge) badge.hidden = false;
    }
  }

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

  // 8. Checksum OS Switcher
  const HASH_CMDS = {
    mac: "shasum -a 256 MilkMySub_*_aarch64.dmg",
    win: "Get-FileHash .\\MilkMySub_*_x64-setup.exe -Algorithm SHA256",
    linux: "sha256sum MilkMySub_*_amd64.deb",
  };

  function setHashOs(os) {
    const cmd = HASH_CMDS[os];
    if (!cmd) return;
    const el = document.getElementById("hash-cmd");
    if (el) el.textContent = cmd;
    document.querySelectorAll("[data-hash-os]").forEach((btn) => {
      btn.setAttribute("aria-pressed", String(btn.getAttribute("data-hash-os") === os));
    });
  }

  document.querySelectorAll("[data-hash-os]").forEach((btn) => {
    btn.addEventListener("click", () => setHashOs(btn.getAttribute("data-hash-os")));
  });
  if (detected?.hashOs) {
    setHashOs(detected.hashOs);
  }

  // 9. Copy-to-clipboard buttons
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
