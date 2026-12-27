# Build and publish a release

A build and a publication are two separate manual actions. No push, tag or schedule starts them.

| Action | Workflow | Result |
| --- | --- | --- |
| Internal build | [Release packages](../.github/workflows/release.yml), `signed` off | Files with `unsigned` in their names, kept for 14 days as a workflow artifact |
| Release build | The same workflow on `main`, `signed` on | Signed macOS and Windows packages, Linux packages without a signature, kept for 14 days |
| Publication | [Publish release](../.github/workflows/publish.yml) on `main` | A tag and a public GitHub release from one earlier release build |

The version has one source: `workspace.package.version` in [Cargo.toml](../Cargo.toml). Update `Cargo.lock` with it. The workflows pin the actions, runner images, Rust, Node.js and the signing tool. The lockfiles pin the libraries and the Tauri CLI. The same commit gives the same inputs, but not identical bytes. Runner updates, Ubuntu packages and the tools that Tauri downloads for the AppImage are not pinned.

## Build on your computer

Install the [development tools](../README.md#develop) and run `npm ci`. Then run `npm run package`. Add `-- --target TRIPLE` for the other Mac processor. An AppImage and a deb also need `libayatana-appindicator3-dev librsvg2-dev patchelf xdg-utils file`.

The packages go to `target/packages/TRIPLE`. This folder also has:

- `build-TRIPLE.json` with the version, commit, tools, checksums and signature type. `changed` is true if the checkout had local changes.
- `dependencies-TRIPLE.json` with the Rust and npm packages from the lockfiles and their licenses. For Linux it also lists the system libraries in the AppImage. It does not list WebView2 or the installer tools.

An unsigned build ignores all `APPLE_` and `AZURE_` variables. Its Mac app has an ad hoc signature, because Apple silicon does not run code without one. Gatekeeper still blocks a downloaded copy. Use it only for tests.

The complete workflow also writes `SHA256SUMS`. It refuses a set with a missing, changed or additional file, or with files from different commits.

## Set up signing

Do this one time in the repository settings. Never put a credential in the repository.

1. Create the environments `release-signing` and `release-publish`.
2. Allow only the `main` branch in both. Add required reviewers. **GitHub creates a missing environment without protection, so do this before the first signed run.**
3. Add these values to `release-signing`.

| Platform | Secrets | Variables |
| --- | --- | --- |
| macOS | `APPLE_CERTIFICATE` (Developer ID Application `.p12` in base64), `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_API_ISSUER`, `APPLE_API_KEY` (key ID), `APPLE_API_PRIVATE_KEY` (text of the `.p8` file) | None |
| Windows | `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET`, `AZURE_TENANT_ID` | `AZURE_ARTIFACT_SIGNING_ENDPOINT`, `AZURE_ARTIFACT_SIGNING_ACCOUNT`, `AZURE_ARTIFACT_SIGNING_CERTIFICATE_PROFILE` |

On macOS, Tauri signs the app and the DMG. Apple notarizes the app, and the ticket is attached to it. The DMG itself is not notarized. On Windows, `artifact-signing-cli` signs the app, the helper and the installer through Azure Artifact Signing. For another certificate service, replace `signCommand` in [release.mjs](../scripts/release.mjs). See the Tauri guides for [macOS](https://v2.tauri.app/distribute/sign/macos/) and [Windows](https://v2.tauri.app/distribute/sign/windows/).

A signed build stops before compilation if a value is missing. It also stops if a signature or the notarization is not valid.

## Publish

1. Set the version and merge it. Run the [Verify workflow](../.github/workflows/verify.yml) for that commit.
2. Run **Release packages** on `main` with `signed` on.
3. Download `signed-packages`. Complete the [manual release checklist](release-verification.md#manual-release-checklist) with these files.
4. Run **Publish release** on `main`. Enter the run ID and the version. A reviewer approves it.

The publication builds nothing. It accepts only a successful signed run on `main`, checks each file again and refuses an existing tag.

If a release has a defect, publish a higher version. Do not replace its files. The Windows installer does not install an older version over a newer one, and an old app cannot open a newer database.
