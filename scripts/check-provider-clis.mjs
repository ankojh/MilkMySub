// Compares installed provider CLIs with the audited fixtures, signed out.
//
//   node scripts/check-provider-clis.mjs codex=/path claude=/path opencode=/path
//
// Each command gets an empty home folder and none of your environment, so it
// cannot see your sign-in. It runs only commands that read state. On Linux with
// strace, every connection is refused and counted, apart from name lookups.
import { spawn, spawnSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { delimiter, dirname, join, resolve } from 'node:path'
import { stripVTControlCharacters } from 'node:util'

const fixture = (name) =>
  JSON.parse(readFileSync(new URL(`../fixtures/providers/${name}.json`, import.meta.url)))
const traced = process.platform === 'linux' && spawnSync('strace', ['-V']).status === 0

/** Runs one command. `requests` are JSON lines, each answered by its id. */
function run(cli, args, requests = []) {
  const root = mkdtempSync(join(tmpdir(), 'mms-check-'))
  const [home, work] = ['home', 'work'].map((name) => join(root, name))
  mkdirSync(home)
  mkdirSync(work)
  const env = {
    PATH: [dirname(process.execPath), '/usr/bin', '/bin'].join(delimiter),
    HOME: home,
    USERPROFILE: home,
    APPDATA: home,
    LOCALAPPDATA: home,
    TMPDIR: root,
    TEMP: root,
    TMP: root,
    ...(process.env.SystemRoot && { SystemRoot: process.env.SystemRoot }),
  }
  const log = join(root, 'connections')
  const refuse = ['-f', '-qq', '-e', 'trace=connect', '-e', 'inject=connect:error=ENETUNREACH', '-o', log]
  const [program, all] = traced ? ['strace', [...refuse, cli, ...args]] : [cli, args]
  return new Promise((done) => {
    const child = spawn(program, all, { cwd: work, env, stdio: ['pipe', 'pipe', 'ignore'] })
    const timer = setTimeout(() => child.kill('SIGKILL'), 30_000)
    const waiting = new Set(requests.map((request) => request.id).filter(Boolean))
    let output = ''
    child.stdin.on('error', () => {})
    child.stdout.on('data', (data) => {
      output += data
      if (!waiting.size) return
      for (const line of output.split('\n').slice(0, -1)) waiting.delete(JSON.parse(line).id)
      // Codex contacts servers a moment after it starts. Stay to count that.
      if (!waiting.size) setTimeout(() => child.stdin.end(), 5_000)
    })
    for (const request of requests) child.stdin.write(`${JSON.stringify(request)}\n`)
    if (!requests.length) child.stdin.end()
    const finish = (code) => {
      clearTimeout(timer)
      const attempts = traced && code !== null
        ? readFileSync(log, 'utf8').split('\n').filter((line) => /AF_INET6?,.*htons\((?!53\)|0\))/.test(line)).length
        : null
      rmSync(root, { recursive: true, force: true })
      done({ code, output: stripVTControlCharacters(output), attempts })
    }
    child.on('error', () => finish(null))
    child.on('close', finish)
  })
}

let failed = false
function report(name, same, { attempts }) {
  failed ||= !same
  const network = attempts === null ? 'connections not watched' : `${attempts} connection attempts${attempts ? ', all refused' : ''}`
  console.log(`${same ? 'ok      ' : 'DIFFERS '} ${name} (${network})`)
}

/** Every field in the fixture has the same value in the answer. */
const matches = (expected, actual) =>
  expected !== null && typeof expected === 'object'
    ? Object.entries(expected).every(([key, value]) => matches(value, actual?.[key]))
    : expected === actual

const parse = (text) => {
  try {
    return JSON.parse(text)
  } catch {
    return undefined
  }
}

const checks = {
  async codex(cli, { signed_out }) {
    const status = await run(cli, ['login', 'status'])
    report('codex login status', status.code === 1, status)
    const server = await run(cli, ['app-server'], [
      { id: 1, method: 'initialize', params: { clientInfo: { name: 'milkmysub-check', title: null, version: '0' } } },
      { method: 'initialized' },
      { id: 2, method: 'account/read', params: { refreshToken: false } },
      { id: 3, method: 'account/rateLimits/read' },
    ])
    const answers = server.output.split('\n').map(parse)
    const answer = (id) => answers.find((line) => line?.id === id)
    report('codex account/read', matches(signed_out.account, answer(2)?.result), server)
    report('codex account/rateLimits/read', matches(signed_out.limits_error, answer(3)?.error), server)
  },
  async claude(cli, { signed_out }) {
    const status = await run(cli, ['auth', 'status', '--json'])
    const same = status.code === signed_out.exit_code && matches(signed_out.account, parse(status.output))
    report('claude auth status --json', same, status)
  },
  async opencode(cli, { signed_out }) {
    const list = await run(cli, ['auth', 'list'])
    const same = list.code === signed_out.exit_code && signed_out.auth_list.every((line) => list.output.includes(line))
    report('opencode auth list', same, list)
  },
}
const fixtures = { codex: 'codex', claude: 'claude-code', opencode: 'opencode-go' }

const chosen = process.argv.slice(2).map((arg) => arg.split(/=(.*)/s))
if (!chosen.length || chosen.some(([name, path]) => !Object.hasOwn(checks, name) || !path)) {
  console.error('usage: node scripts/check-provider-clis.mjs codex=/path claude=/path opencode=/path')
  process.exit(2)
}
await Promise.all(chosen.map(async ([name, path]) => {
  const cli = resolve(path)
  const { provenance, cases } = fixture(fixtures[name])
  const version = await run(cli, ['--version'])
  report(`${name} --version is ${provenance.cli_version}`, version.output.includes(provenance.cli_version), version)
  await checks[name](cli, cases)
}))
process.exitCode = failed ? 1 : 0
