// Builds and checks release packages. It never publishes anything.
//
//   npm run package                      unsigned, for this computer
//   npm run package -- --target <triple> --signed
//   node scripts/release.mjs check <folder> --version 0.1.0 --commit <sha> --signed
//
// The version comes from Cargo.toml. See docs/releasing.md.
import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import {
  copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync,
} from 'node:fs'
import { tmpdir } from 'node:os'
import { basename, dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseArgs } from 'node:util'

const root = dirname(dirname(fileURLToPath(import.meta.url)))
const apple = ['APPLE_CERTIFICATE', 'APPLE_CERTIFICATE_PASSWORD', 'APPLE_SIGNING_IDENTITY', 'APPLE_API_ISSUER', 'APPLE_API_KEY', 'APPLE_API_KEY_PATH']
const azure = ['AZURE_CLIENT_ID', 'AZURE_CLIENT_SECRET', 'AZURE_TENANT_ID', 'AZURE_ARTIFACT_SIGNING_ENDPOINT', 'AZURE_ARTIFACT_SIGNING_ACCOUNT', 'AZURE_ARTIFACT_SIGNING_CERTIFICATE_PROFILE']
const targets = {
  'aarch64-apple-darwin': { os: 'darwin', bundles: 'app,dmg', files: ['aarch64.dmg'], needs: apple },
  'x86_64-apple-darwin': { os: 'darwin', bundles: 'app,dmg', files: ['x64.dmg'], needs: apple },
  'x86_64-pc-windows-msvc': { os: 'win32', bundles: 'nsis', files: ['x64-setup.exe'], needs: azure },
  'x86_64-unknown-linux-gnu': { os: 'linux', bundles: 'appimage,deb', files: ['amd64.AppImage', 'amd64.deb'], needs: [] },
}

function fail(message) {
  console.error(`release: ${message}`)
  process.exit(1)
}

function run(command, args, options = {}) {
  const result = spawnSync(command, args, { cwd: root, encoding: 'utf8', maxBuffer: 1 << 28, ...options })
  if (result.error || result.status !== 0) {
    fail(`${basename(command)} failed: ${result.error?.message ?? result.stderr ?? `exit code ${result.status}`}`)
  }
  return result.stdout?.trim()
}

const sha256 = (file) => createHash('sha256').update(readFileSync(file)).digest('hex')
const name = (version, file, signed) =>
  `MilkMySub_${version}_${signed ? file : file.replace(/(\.[^.]+)$/, '-unsigned$1')}`

function build(target, signed) {
  const { os, bundles, files, needs } = targets[target] ?? fail(`unknown target ${target}`)
  if (process.platform !== os) fail(`${target} needs ${os}`)
  const env = { ...process.env }
  if (signed) {
    const missing = needs.filter((key) => !env[key])
    if (missing.length) fail(`signing needs ${missing.join(', ')}`)
    if (os === 'darwin' && !env.APPLE_SIGNING_IDENTITY.startsWith('Developer ID Application:'))
      fail('APPLE_SIGNING_IDENTITY must be a Developer ID Application identity')
  } else {
    // An unsigned build never uses credentials that happen to be present.
    for (const key of Object.keys(env)) if (/^(APPLE|AZURE)_/.test(key)) delete env[key]
    // Apple Silicon runs only signed code. "-" is a signature without identity.
    if (os === 'darwin') env.APPLE_SIGNING_IDENTITY = '-'
  }
  const commit = run('git', ['rev-parse', 'HEAD'])
  const changed = run('git', ['status', '--porcelain']) !== ''
  if (signed && changed) fail('a signed build needs a clean checkout')

  const temporary = mkdtempSync(join(tmpdir(), 'mms-release-'))
  const args = [join(root, 'node_modules/@tauri-apps/cli/tauri.js'), 'build', '--ci', '--target', target, '--bundles', bundles]
  if (signed && os === 'win32') {
    const config = join(temporary, 'sign.json')
    const sign = ['-e', env.AZURE_ARTIFACT_SIGNING_ENDPOINT, '-a', env.AZURE_ARTIFACT_SIGNING_ACCOUNT, '-c', env.AZURE_ARTIFACT_SIGNING_CERTIFICATE_PROFILE, '-d', 'MilkMySub', '%1']
    writeFileSync(config, JSON.stringify({ bundle: { windows: { signCommand: { cmd: 'artifact-signing-cli', args: sign } } } }))
    args.push('--config', config)
  }
  const metadata = JSON.parse(run('cargo', ['metadata', '--locked', '--format-version', '1', '--filter-platform', target]))
  const { version } = metadata.packages.find((p) => p.name === 'milkmysub')
  const release = join(metadata.target_directory, target, 'release')
  // A package from an earlier build must not pass for this one.
  rmSync(join(release, 'bundle'), { recursive: true, force: true })
  run(process.execPath, [...args, '--', '--locked'], { env, stdio: 'inherit' })
  rmSync(temporary, { recursive: true, force: true })

  const bundle = join(release, 'bundle')
  const out = join(root, 'target/packages', target)
  rmSync(out, { recursive: true, force: true })
  mkdirSync(out, { recursive: true })
  const packages = files.map((file) => {
    const kind = { dmg: 'dmg', exe: 'nsis', AppImage: 'appimage', deb: 'deb' }[file.split('.').pop()]
    const from = join(bundle, kind, `MilkMySub_${version}_${file}`)
    const signature = inspect(kind, from, bundle, signed)
    const to = join(out, name(version, file, signed))
    copyFileSync(from, to)
    return { name: basename(to), bytes: statSync(to).size, sha256: sha256(to), signature }
  })
  const inventory = `dependencies-${target}.json`
  writeFileSync(join(out, inventory), JSON.stringify(dependencies(metadata, bundle), null, 2) + '\n')
  const manifest = {
    version, commit, changed, target, signed,
    tools: { rust: run('rustc', ['--version']), node: process.version, tauri: run(process.execPath, [args[0], '--version']) },
    packages,
    inventory: { name: inventory, sha256: sha256(join(out, inventory)) },
  }
  writeFileSync(join(out, `build-${target}.json`), JSON.stringify(manifest, null, 2) + '\n')
  console.log(`Packages are in ${out}`)
}

/** Checks the content and the signature that was asked for. */
function inspect(kind, file, bundle, signed) {
  if (kind === 'dmg') {
    const app = join(bundle, 'macos/MilkMySub.app')
    if (!existsSync(join(app, 'Contents/MacOS/milkmysub-status-line'))) fail('the app lacks the status line helper')
    run('codesign', ['--verify', '--deep', '--strict', app])
    run('hdiutil', ['verify', file])
    if (!signed) return 'ad hoc'
    run('codesign', ['--verify', '--strict', file])
    run('xcrun', ['stapler', 'validate', app])
    run('spctl', ['--assess', '--type', 'execute', app])
    return 'Developer ID, app notarized'
  }
  if (kind === 'nsis') {
    const command = '(Get-AuthenticodeSignature -LiteralPath $env:MMS_FILE).Status.ToString()'
    const env = { ...process.env, MMS_FILE: file }
    // PowerShell 7 passes on its module path, and Windows PowerShell cannot load those modules.
    for (const key of Object.keys(env)) if (key.toLowerCase() === 'psmodulepath') delete env[key]
    const status = run('powershell', ['-NoProfile', '-Command', command], { env })
    if (status !== (signed ? 'Valid' : 'NotSigned')) fail(`the installer signature is ${status}`)
    return signed ? 'Authenticode' : 'none'
  }
  if (kind === 'deb') {
    const content = run('dpkg-deb', ['--contents', file])
    if (!content.includes('usr/bin/milkmysub-status-line')) fail('the deb lacks the status line helper')
  } else if (!existsSync(join(bundle, 'appimage/MilkMySub.AppDir/usr/bin/milkmysub-status-line'))) {
    fail('the AppImage lacks the status line helper')
  }
  return 'none'
}

/** What the lockfiles put into the app, or used to build it. */
function dependencies({ packages, resolve: graph }, bundle) {
  const nodes = new Map(graph.nodes.map((node) => [node.id, node]))
  const uses = new Map()
  const visit = (id, use) => {
    if (uses.get(id) === use || uses.get(id) === 'runtime') return
    uses.set(id, use)
    for (const { pkg, dep_kinds } of nodes.get(id).deps) {
      if (dep_kinds.some((d) => d.kind === null)) visit(pkg, use)
      if (dep_kinds.some((d) => d.kind === 'build')) visit(pkg, 'build')
    }
  }
  visit(packages.find((p) => p.name === 'milkmysub').id, 'runtime')
  const cargo = packages
    .filter((p) => p.source && uses.has(p.id))
    .map((p) => ({ name: p.name, version: p.version, license: p.license ?? 'see package', source: p.source, use: uses.get(p.id) }))
  const lock = JSON.parse(readFileSync(join(root, 'package-lock.json')))
  const npm = Object.entries(lock.packages)
    .filter(([path]) => path)
    .map(([path, p]) => ({ name: path.split('node_modules/').pop(), version: p.version, license: p.license ?? 'see package', integrity: p.integrity, use: p.dev ? 'build' : 'runtime' }))
  const system = join(bundle, 'appimage/MilkMySub.AppDir/usr/lib')
  const libraries = existsSync(system)
    ? readdirSync(system, { recursive: true }).map(String).filter((file) => /\.so(\.|$)/.test(file)).sort()
    : []
  return { cargo, npm, appimage_libraries: libraries }
}

/** Checks a complete set from one commit and writes SHA256SUMS. */
function check(folder, { version, commit, signed = false }) {
  const expected = new Set()
  const lines = []
  for (const [target, { files }] of Object.entries(targets)) {
    const own = `build-${target}.json`
    if (!existsSync(join(folder, own))) fail(`${own} is missing`)
    const build = JSON.parse(readFileSync(join(folder, own)))
    if (build.target !== target || build.signed !== signed || build.changed) fail(`${own} is not a clean ${signed ? 'signed' : 'unsigned'} build`)
    if (build.version !== version || build.commit !== commit) fail(`${own} has another version or commit`)
    const names = files.map((file) => name(version, file, signed))
    if (build.packages.map((p) => p.name).join() !== names.join()) fail(`${own} lists other packages`)
    if (build.inventory.name !== `dependencies-${target}.json`) fail(`${own} lists another inventory`)
    for (const file of [...build.packages, build.inventory]) {
      if (!existsSync(join(folder, file.name)) || sha256(join(folder, file.name)) !== file.sha256) fail(`${file.name} is missing or changed`)
      expected.add(file.name)
    }
    expected.add(own)
  }
  const extra = readdirSync(folder).filter((file) => !expected.has(file) && file !== 'SHA256SUMS')
  if (extra.length) fail(`unexpected files: ${extra.join(', ')}`)
  for (const file of [...expected].sort()) lines.push(`${sha256(join(folder, file))}  ${file}\n`)
  const sums = join(folder, 'SHA256SUMS')
  if (existsSync(sums) && readFileSync(sums, 'utf8') !== lines.join('')) fail('SHA256SUMS does not match')
  writeFileSync(sums, lines.join(''))
  console.log(`${expected.size} files are complete and unchanged`)
}

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: { target: { type: 'string' }, signed: { type: 'boolean' }, version: { type: 'string' }, commit: { type: 'string' } },
})
if (positionals[0] === 'build') {
  build(values.target ?? run('rustc', ['--print', 'host-tuple']), values.signed ?? false)
} else if (positionals[0] === 'check' && positionals[1] && values.version && values.commit) {
  check(resolve(positionals[1]), values)
} else {
  fail('use build or check, see the top of this file')
}
