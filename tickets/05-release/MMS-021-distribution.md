# MMS-021 · Package and document the standalone desktop app

**Milestone** First release

**Requires** [MMS-020](../05-release/MMS-020-integration.md)

[Ticket index and shared requirements](../README.md)

## Outcome

A user can install, run, update, and remove the app without installing Rust, Node.js, or Python.

## Implementation

1. Add repeatable release builds for macOS on Intel and Apple Silicon, Windows x64, and Linux x64. Produce a macOS app and DMG, a Windows installer, and Linux AppImage and Debian packages. Document minimum OS, webview, and Linux tray dependencies.
2. Create a release workflow with pinned build tools and one version source. Generate checksums and a dependency inventory. Separate unsigned internal artifacts from signed release packages. Document macOS signing and notarization and Windows signing. Keep signing credentials outside the repository.
3. Make production publication a separate explicit release action. Fail clearly if required signing credentials are absent. Do not publish a build as part of this ticket.
4. Test upgrade with an earlier database fixture, a paused user, and an existing login registration. Preserve consent and prevent duplicate startup entries. Include recovery instructions for a failed migration.
5. Write a short quick start with screenshots, supported provider versions, CLI installation links, account setup, monitoring limits, schedule preview, privacy, and known limitations. Explain when the app must be running and what happens during sleep.
6. Document uninstall, optional data removal, and restoration of any approved status line configuration. Never remove a provider login or CLI.

## Acceptance tests

- [ ] Install a packaged build on each supported OS using a clean user profile. Check discovery, tray or window access, startup settings, scheduling, and quit.
- [ ] Verify checksums and signing status for each artifact. Record any manual platform checks that remain.
- [ ] Upgrade a profile containing pending and uncertain actions. Verify that no prior request repeats.
- [ ] Uninstall and follow the cleanup guide. Confirm no MilkMySub startup entry remains and provider tools still work.

## Reference

[Tauri distribution guide](https://v2.tauri.app/distribute/)
