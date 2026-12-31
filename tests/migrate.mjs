import { storage } from './storage.mjs'
// Isolated integration test. Workers share a daemon but use distinct random names.
// Only the game process is replaced with sleep. Bind mounts and isolated host ports are real.
import { DatabaseSync } from 'node:sqlite'
import { spawn, execFileSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, writeFileSync, symlinkSync, unlinkSync } from 'node:fs'
import { resolve } from 'node:path'
import { setTimeout as wait } from 'node:timers/promises'
import assert from 'node:assert/strict'
import schema from '../web/settings.json' with { type: 'json' }
const procs = [],
  prefix = 'move-' + crypto.randomUUID().slice(0, 8) + '-'
const docker = (...args) => execFileSync('docker', args, { encoding: 'utf8' }).trim()
const cli = execFileSync('which', ['docker'], { encoding: 'utf8' }).trim()
const key = crypto.randomUUID()
const port = 35000 + Math.floor(Math.random() * 5000)
function start(i) {
  const cwd = resolve(mkdtempSync('.cache/move-'))
  symlinkSync(resolve('target'), cwd + '/target')
  writeFileSync(
    cwd + '/docker',
    `#!/bin/sh
exec "${process.execPath}" shim.cjs "$@"`,
    { mode: 0o700 },
  )
  writeFileSync(
    cwd + '/shim.cjs',
    `
const {spawnSync}=require('node:child_process')
const prefix='${prefix}${i}-'
const args=process.argv.slice(2).map(s=>s.replaceAll('hosted-mc-',prefix))
if(args[0]==='info'){console.log("8 16746020864");process.exit()}
if(args[0]==='ps' && args.at(-1)==='{{.Names}}')process.exit()
if(args[0]==='stats'){console.log("example 0.3% 3MiB / 3GiB");process.exit()}
if(args[0]==='exec'){console.log("There are 2 players");process.exit()}
if(args.at(-1).startsWith('itzg/')){
  args.splice(-1,1,'--init','debian:bookworm-slim','sh','-c','trap "exit 0" TERM; sleep 3600 & wait')
}
if(args[0]==='create' && require("node:fs").existsSync('fail'))process.exit(1)
if(args[0]==='volume'&&args[1]==='ls'){
 const out=spawnSync('${cli}',args,{encoding:'utf8'})
 process.stdout.write(out.stdout.replaceAll(prefix,'hosted-mc-'))
 process.exit(out.status)
}
process.exit(spawnSync('${cli}',args,{stdio:'inherit'}).status)
`,
  )
  const proc = spawn(resolve('target/debug/hosted'), [], {
    cwd,
    env: {
      ...storage(cwd),
      BILLING: 'false',
      GAME_PORT_RANGE: port + 30 + '-' + (port + 50),
      BIND: '127.0.0.1:' + (port + i),
      REDIS_URL: 'redis://127.0.0.1:6381/11',
      ...(i ? { WORKER_KEY: key } : {}),
    },
    stdio: ['ignore', 'pipe', 'inherit'],
  })
  procs.push(proc)
  return cwd
}
let cookie = ''
async function api(path, data, status = 200) {
  const r = await fetch('http://127.0.0.1:' + port + '/api/' + path, {
    method: data ? 'POST' : 'GET',
    headers: { cookie, 'content-type': 'application/json', 'x-hosted': '1' },
    body: JSON.stringify(data),
  })
  const v = await r.json()
  assert.equal(r.status, status, path + ' ' + JSON.stringify(v.error))
  cookie = r.headers.get('set-cookie')?.split(';')[0] || cookie
  return v
}
async function done(failed = false) {
  for (let i = 0; i < 200; i++) {
    await wait(500)
    const rows = (await api('workspace')).fleet
    if (rows.some((r) => r.error)) {
      if (failed && rows[0].phase === 'failed') return
      throw Error(JSON.stringify(rows))
    }
    if (rows.every((r) => !r.phase)) {
      assert(!failed)
      return
    }
  }
  throw Error('migration timeout')
}
try {
  const base = start(0)
  start(1)
  const dst = start(2)
  await new Promise((ok, fail) => {
    procs[0].stdout.once('data', ok)
    procs[0].once('exit', fail)
  })
  const admin = { login: 'admin', password: crypto.randomUUID() }
  await api('auth/setup', admin)
  const db = new DatabaseSync(base + '/data/hosted.db')
  for (const i of [1, 2]) {
    const url = 'http://127.0.0.1:' + (port + i)
    assert.equal((await fetch(url)).status, 403)
    assert.equal(
      (await fetch(url + '/api/workspace', { headers: { authorization: 'Bearer ' + key } })).status,
      404,
    )
    assert.equal((await fetch(url + '/worker/archive/1/foo', { method: 'POST' })).status, 403)
    db.prepare('INSERT INTO nodes(url,secret,enabled) VALUES(?,?,?)').run(url, key, i === 1 ? 1 : 0)
  }
  await api('nodes', { id: 0, enabled: false })
  const user = { login: 'member', password: crypto.randomUUID() }
  await api('auth/register', user)
  assert.deepEqual((await api('workspace')).fleet, [])
  const config = {
    cover: 1,
    name: 'Moving',
    version: '1.21.1',
    loader: 'Paper',
    commands: ['tp'],
    mods: [],
    ram: 1,
    cpu: 1,
    settings: Object.fromEntries(
      Object.values(schema).flatMap((g) => Object.entries(g).map(([k, v]) => [k, v[1]])),
    ),
  }
  for (const i of [1, 2]) {
    await api('servers', { owner: 2, config })
    await api('servers/' + i + '/start', { eula: true })
    if (i === 2) await api('servers/2/stop', {})
  }
  docker(
    'exec',
    prefix + '1-1',
    'sh',
    '-c',
    'mkdir /data/world; head -c 5000000 /dev/urandom >/data/world/chunks',
  )
  const ports = () => db.prepare('SELECT id,port FROM servers ORDER BY id').all()
  const initial = ports()
  const hash = docker('exec', prefix + '1-1', 'sha256sum', '/data/world/chunks')
  await api('auth/login', admin)
  await api('nodes', { id: 2, enabled: true })
  writeFileSync(dst + '/fail', '')
  await api('migrate', { source: 1, target: 2, id: 1 })
  await api('servers/1/delete', {}, 400)
  await done(true)
  assert.equal(docker('exec', prefix + '1-1', 'sha256sum', '/data/world/chunks'), hash)
  unlinkSync(dst + '/fail')
  await api('migrate', { source: 1, target: 2 })
  await done()
  assert.equal(docker('exec', prefix + '2-1', 'sha256sum', '/data/world/chunks'), hash)
  assert.equal(docker('inspect', '--format', '{{.State.Status}}', prefix + '2-2'), 'created')
  assert.equal(docker('volume', 'ls', '--filter', 'name=^' + prefix + '1-', '-q'), '')
  assert.equal(docker('ps', '-aq', '--filter', 'name=^/' + prefix + '1-'), '')
  await api('migrate', { source: 2, target: 1, id: 2 })
  await done()
  assert.equal(docker('inspect', '--format', '{{.State.Status}}', prefix + '1-2'), 'created')
  assert.deepEqual(ports(), initial)
  const used = storage(base).HOSTED_STORAGE + '/2/used'
  writeFileSync(used, '5000000000')
  await api('servers/2/start', { eula: true }, 400)
  assert.equal(docker('exec', prefix + '2-1', 'sha256sum', '/data/world/chunks'), hash)
  unlinkSync(used)
  await api('servers/2/delete', {})
  await api('auth/login', user)
  await api('servers/1/delete', {})
  assert.equal(docker('volume', 'ls', '--filter', 'name=^' + prefix, '-q'), '')
  assert.equal(docker('ps', '-aq', '--filter', 'name=^/' + prefix), '')
  assert.equal(docker('network', 'ls', '--filter', 'name=^' + prefix, '-q'), '')
  db.close()
  console.log('Verified rollback, running/stopped migration, file hashes, worker isolation and deletion')
} finally {
  for (const proc of procs) proc.kill()
  for (const i of [1, 2])
    for (const j of [1, 2]) {
      const n = prefix + i + '-' + j
      for (const args of [
        ['rm', '-f', n],
        ['volume', 'rm', n + '-Paper-1.21.1'],
        ['network', 'rm', n + '-net'],
      ]) {
        try {
          execFileSync('docker', args, { stdio: 'ignore' })
        } catch {}
      }
    }
}
