import { readFileSync } from "node:fs";
import { JSDOM } from "jsdom";
import { expect, it, vi } from "vitest";

const binaries = ["mms-macos-arm64", "mms-macos-x64", "mms-linux-x64", "mms-windows-x64.exe"];
const assets = [...binaries, "SHA256SUMS"].map((name) => ({ name, size: 100 }));
const release = { tag_name: "cli-v0.1.0", assets };

async function check(releases) {
  const { window } = new JSDOM(readFileSync("site/index.html", "utf8"), { runScripts: "outside-only" });
  window.matchMedia = () => ({ matches: false, addEventListener() {} });
  window.fetch = vi.fn(async () => ({ ok: !!releases, json: async () => releases }));
  window.eval(readFileSync("site/app.js", "utf8"));
  expect(window.fetch).not.toHaveBeenCalled();
  const get = (selector) => window.document.querySelector(selector);
  get("#check-release").click();
  await vi.waitFor(() => expect(get("#check-release").disabled).toBe(false));
  expect(window.fetch).toHaveBeenCalledOnce();
  return get;
}

it("pairs each CLI with the checksum file from one complete release", async () => {
  const get = await check([
    { ...release, tag_name: "v0.2.0" },
    { ...release, tag_name: "cli-v0.2.0", assets: assets.slice(0, -1) },
    release,
  ]);
  const base = "https://github.com/ankojh/MilkMySub/releases/download/cli-v0.1.0/";
  expect(get("#release-links").hidden).toBe(false);
  for (const file of binaries) {
    get(`[data-asset="${file}"]`).click();
    expect(get("#binary-link").href).toBe(base + file);
    expect(get("#sums-link").href).toBe(base + "SHA256SUMS");
    expect(get("#hash-cmd").textContent).toContain(file);
    expect(get("#run-cmd").textContent).toContain(file + " --version");
  }
});

it("keeps the source install available without a usable public release", async () => {
  for (const result of [null, [], [
    { ...release, draft: true },
    { ...release, prerelease: true },
    { ...release, assets: assets.slice(1) },
  ]]) {
    const get = await check(result);
    expect(get("#release-links").hidden).toBe(true);
    expect(get("#cargo-fallback").hidden).toBe(result === null);
    expect(get("#binary-steps").hidden).toBe(result !== null);
    expect(get("#binary-link").hasAttribute("href")).toBe(false);
    expect(get("#cli-install-code").textContent).toContain("cargo install --locked --git");
  }
});
