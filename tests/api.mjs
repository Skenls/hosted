import { storage } from './storage.mjs'
import { DatabaseSync } from 'node:sqlite'
import { createServer } from 'node:net'
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { unlinkSync, mkdirSync, mkdtempSync, symlinkSync, writeFileSync, readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
import schema from '../web/settings.json' with { type: 'json' }
const bind = '127.0.0.1:' + (18083 + Math.floor(Math.random() * 2000))
mkdirSync('.cache', { recursive: true })
const cwd = mkdtempSync('.cache/test-')
symlinkSync(resolve('web'), cwd + '/web')
// A fake CLI records launch options without starting Minecraft or accepting a license.
writeFileSync(
  cwd + '/docker',
  `#!/bin/sh
case "$1" in
 info) echo '8 16746020864' ;;
 run) printf '%s\\n' "$@" > arguments; touch running ;;
 ps) if test "$2" = -a && test -f running; then echo running; fi ;;
 exec) echo 'There are 3 of a max of 20 players online: One, Two, Three' ;;
 volume) if test -f fail; then exit 1;fi ;;
 stats) if test "$5" = hosted-mc-1; then echo '12.30% 1.5GiB / 3GiB';else echo 'example 12.30% 1.5GiB / 3GiB';fi ;;
 stop) unlink running ;;
esac
`,
  { mode: 0o700 },
)
const sandbox = storage(cwd)
const occupied = createServer()
const proc = spawn(resolve('target/debug/hosted'), [], {
  cwd,
  env: {
    ...process.env,
    ...sandbox,
    GAME_PORT_RANGE: '25565-25567',
    BIND: bind,
    REDIS_URL: 'redis://127.0.0.1:6381/14',
    CURSEFORGE_API_KEY: '',
    BILLING: 'false',
    LARP_KEY: '',
  },
  stdio: ['ignore', 'pipe', 'inherit'],
})
const url = 'http://' + bind + '/api/'
let admin = '',
  user = ''
async function call(path, cookie = '', data, status = 200) {
  const raw = Buffer.isBuffer(data)
  const response = await fetch(url + path, {
    headers: {
      cookie,
      'x-hosted': '1',
      'content-type': raw ? 'application/octet-stream' : 'application/json',
    },
    method: data === undefined ? 'GET' : 'POST',
    body: raw ? data : JSON.stringify(data),
  })
  const body = await response.json()
  assert([status].flat().includes(response.status), response.status + ' ' + path + ' ' + (body.error || ''))
  return path.startsWith('auth/') ? response.headers.get('set-cookie')?.split(';')[0] : body
}
try {
  await new Promise((ok, fail) => {
    proc.stdout.once('data', ok)
    proc.once('exit', () => fail(new Error('API did not start')))
    proc.once('error', fail)
  })
  assert.equal((await call('workspace')).setup, true)
  const owner = { login: 'owner', password: crypto.randomUUID() }
  const player = { login: 'player', password: crypto.randomUUID(), admin: false, blocked: false }
  admin = await call('auth/setup', '', owner)
  await call('auth/setup', '', player, 403)
  await call('users', admin, player)
  user = await call('auth/login', '', player)
  const registered = await call('auth/register', '', {
    login: 'new-user',
    password: crypto.randomUUID(),
    admin: true,
  })
  const newbie = await call('workspace', registered)
  assert.equal(newbie.users[0].admin, false)
  assert(newbie.versions.releases.includes('1.0'))
  assert(!newbie.versions.recommended.includes('1.0'))
  await call('nodes', registered, { id: 0, enabled: false }, 403)
  const uid = (await call('workspace', user)).me
  assert.equal(uid, 2)
  await call('workspace?owner=1', user, undefined, 403)
  await call('users', user, player, 403)
  await call('layout/1', user, {}, 403)
  const layout = { widgets: ['cpu'], positions: { cpu: { x: 31, y: 2 } } }
  await call('layout/' + uid, user, layout)
  assert.deepEqual((await call('workspace?owner=2', admin)).layout, layout)
  const config = {
    name: 'Мир',
    loader: 'Fabric',
    version: '1.21.1',
    cover: 1,
    cpu: 0.25,
    ram: 0.5,
    settings: Object.fromEntries(
      Object.values(schema).flatMap((group) => Object.entries(group).map(([k, v]) => [k, v[1]])),
    ),
    mods: [],
  }
  const payload = { config, owner: uid }
  await call('servers', user, { config, owner: 1 }, 403)
  await call('servers', user, { ...payload, config: { ...config, ram: 0 } }, 400)
  await call('servers', user, { ...payload, config: { ...config, cpu: 0.3 } }, 400)
  await call(
    'servers',
    user,
    { ...payload, config: { ...config, mods: [{ source: 'JAR', key: 'test', title: 'local' }] } },
    403,
  )
  config.settings.ONLINE_MODE = false
  await call('servers', user, { config: { ...config, version: '25w12a' }, owner: uid }, 400)
  const { id } = await call('servers', user, payload)
  await call('servers', admin, { ...payload, id })
  for (const change of [
    { loader: 'Paper' },
    { version: '1.20.1' },
    { settings: { ...config.settings, SEED: 'new' } },
    { commands: ['op'] },
  ]) {
    await call('servers', user, { ...payload, id, config: { ...config, ...change } }, 400)
  }
  await call('migrate', user, { source: 0, target: 1, id }, 403)
  await call('servers/' + id + '/delete', registered, {}, 403)
  await call('servers/' + id + '/start', user, {}, 400)
  await call('upload/' + id + '?title=test.jar', user, Buffer.from('test'), 403)
  await call('upload/' + id + '?title=test.jar', admin, Buffer.from('test'), 400)
  await call('search?source=CurseForge&q=test&loader=Fabric&version=1.21.1', user, undefined, 400)
  if (process.env.LIVE_MODS) {
    const mods = await call('search?source=Modrinth&q=Lithium&loader=Fabric&version=1.21.1', user)
    const lithium = mods.find((m) => m.key === 'gvQqBUqZ')
    assert(lithium)
    await call('servers', user, { ...payload, id, config: { ...config, mods: [lithium] } })
    assert.match((await call('workspace', user)).servers[0].mods[0].file, /^[a-f0-9]{64}\.jar$/)
    console.log('Live Modrinth test passed')
  }
  await call('servers/' + id + '/start', user, { eula: true })
  const args = readFileSync(cwd + '/arguments', 'utf8').split('\n')
  assert.equal(args[args.indexOf('--cpus') + 1], '0.25')
  assert.equal(args[args.indexOf('--memory') + 1], '1280m')
  assert(args.includes('MEMORY=512M'))
  for (const flag of [
    'AUTOSTOP_TIMEOUT_INIT=600',
    'AUTOSTOP_TIMEOUT_EST=600',
    'ENABLE_AUTOSTOP=TRUE',
    'TYPE=FABRIC',
    'ONLINE_MODE=false',
    'ENFORCE_SECURE_PROFILE=false',
    'VERSION=1.21.1',
    '--restart=no',
    '127.0.0.1:25565:25565',
    'itzg/minecraft-server:java21',
  ])
    assert(args.includes(flag), flag)
  await call('servers', user, { ...payload, id }, 400)
  for (let i = 0; i < 60; i++) {
    const stats = (await call('workspace', user)).servers[0].stats
    if (stats.state === 'on') {
      assert.equal(stats.players, 3)
      assert.equal(stats.memory, 1536)
      assert.equal(stats.cpu, 12.3)
      break
    }
    if (i === 59) assert.fail('metrics timeout')
    await delay(250)
  }
  await call('servers/' + id + '/stop', admin, {})
  const list = () => call('workspace', user)
  assert.equal((await list()).servers[0].port, 25565)
  const used = sandbox.HOSTED_STORAGE + '/2/used'
  writeFileSync(used, '5000000000')
  assert.equal((await list()).disk.warning, true)
  await Promise.all([
    call('servers', user, payload, 400),
    call('servers/' + id + '/start', user, { eula: true }, 400),
    call('upload/' + id + '?title=test.jar', admin, Buffer.from('PK\x03\x04'), 400),
  ])
  unlinkSync(used)
  const db = new DatabaseSync(cwd + '/data/hosted.db')
  const { storage: token } = db.prepare('SELECT storage FROM servers WHERE id=?').get(id)
  const file = sandbox.HOSTED_STORAGE + '/2/' + id + '-' + token + '/world/original'
  writeFileSync(file, 'preserved')
  db.prepare('UPDATE servers SET storage=NULL WHERE id=?').run(id)
  writeFileSync(used, '6000000000')
  await call('servers/' + id + '/start', user, { eula: true }, 400)
  await call('servers', user, payload, 400)
  assert.equal(readFileSync(file, 'utf8'), 'preserved')
  assert.match((await list()).disk.error, /импорта/)
  db.prepare('UPDATE servers SET storage=? WHERE id=?').run(token, id)
  db.close()
  unlinkSync(used)
  writeFileSync(cwd + '/unsupported', '')
  await call('servers', user, payload, 400)
  unlinkSync(cwd + '/unsupported')
  await new Promise((resolve) => occupied.listen(25566, '127.0.0.1', resolve))
  const results = await Promise.all([1, 2].map(() => call('servers', user, payload, [200, 400])))
  assert.equal(results.filter((x) => x.id).length, 1)
  assert.deepEqual(
    (await list()).servers.map((s) => s.port),
    [25565, 25567],
  )
  writeFileSync(cwd + '/fail', '')
  await call('servers/' + id + '/delete', user, {}, 503)
  await call('servers', user, payload, 400)
  unlinkSync(cwd + '/fail')
  await call('servers/' + id + '/delete', user, {})
  const next = await call('servers', user, payload)
  assert(next.id > id)
  assert.equal((await list()).servers.find((s) => s.id === next.id).port, 25565)
  await call('servers/' + next.id + '/delete', user, {})
  await call('users', admin, { ...player, id: uid, blocked: true, password: '' })
  assert.equal((await call('workspace', user)).me, undefined)
  await call('auth/login', '', player, 400)
  await call('servers/' + results.find((x) => x.id).id + '/delete', admin, {})
  assert.equal((await call('workspace?owner=2', admin)).servers.length, 0)
  console.log('Session, permissions, server, layout and validation checks passed')
} finally {
  occupied.close()
  proc.kill()
}
