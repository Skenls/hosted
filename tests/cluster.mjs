import { storage } from './storage.mjs'
import { DatabaseSync } from 'node:sqlite'
import { spawn } from 'node:child_process'
import { mkdirSync, mkdtempSync, writeFileSync, unlinkSync, readFileSync, existsSync } from 'node:fs'
import { resolve } from 'node:path'
import { setTimeout as wait } from 'node:timers/promises'
import assert from 'node:assert/strict'
import schema from '../web/settings.json' with { type: 'json' }
mkdirSync('.cache', { recursive: true })
const remoteStorage = process.env.TEST_STORAGE_NODE === '1'
const processes = []
function start(port, cores, extra) {
  const cwd = resolve(mkdtempSync('.cache/node-'))
  writeFileSync(
    cwd + '/docker',
    `#!/bin/sh
case "$1" in
 info) echo '${cores} 16746020864' ;;
 stats) echo 'example ${port === 19285 ? 380 : 10}.0% 50MiB / 3GiB'
 if test -f running; then echo 'hosted-mc-1 0% 64MiB / 8GiB';fi ;;
 inspect) echo '4000000000 9395240960' ;;
 ps) if test "$2" = -a && test -f running; then echo running; fi ;;
 run) printf '%s\\n' "$@" > arguments; touch running ;;
 stop) unlink running ;;
 exec) echo 'There are 0 of a max of 10 players online' ;;
esac
`,
    { mode: 0o700 },
  )
  const p = spawn(resolve('target/debug/hosted'), [], {
    cwd,
    env: {
      ...storage(cwd),
      BIND: '127.0.0.1:' + port,
      REDIS_URL: 'redis://127.0.0.1:6381/12',
      BILLING: 'true',
      ...extra,
    },
    stdio: ['ignore', 'pipe', 'inherit'],
  })
  processes.push(p)
  return cwd
}
let cookie = ''
async function post(path, data, status = 200) {
  const response = await fetch('http://127.0.0.1:19283/api/' + path, {
    method: data ? 'POST' : 'GET',
    body: JSON.stringify(data),
    headers: { cookie, 'content-type': 'application/json', 'x-hosted': '1' },
  })
  const result = await response.json()
  assert.equal(response.status, status, path + ' ' + (result.error || ''))
  cookie = response.headers.get('set-cookie')?.split(';')[0] || cookie
  return result
}
try {
  const panel = start(19283, 2, remoteStorage ? { HOSTED_STORAGE_NODE: '2', HOSTED_STORAGE: '' } : {})
  const key = crypto.randomUUID()
  const busy = start(19285, 6, { WORKER_KEY: key })
  const worker = start(19284, 6, { WORKER_KEY: key })
  await new Promise((ok, fail) => {
    processes[0].stdout.once('data', ok)
    processes[0].once('exit', () => fail(Error('Panel exited')))
  })
  await post('auth/setup', { login: 'sysadmin', password: crypto.randomUUID() })
  const url = 'http://127.0.0.1:19284'
  assert.equal((await fetch(url + '/worker/capacity', { method: 'POST' })).status, 403)
  await post('nodes', { url, key, enabled: true }, 400)
  const db = new DatabaseSync(panel + '/data/hosted.db')
  // Local test transport only. Admin API must reject HTTP in real deployments.
  db.prepare('INSERT INTO nodes(url,secret) VALUES(?,?)').run('http://127.0.0.1:19285', key)
  db.prepare('INSERT INTO nodes(url,secret) VALUES(?,?)').run(url, key)
  await post('nodes', { id: 0, enabled: false })
  const space = await post('workspace')
  if (remoteStorage) {
    assert.equal(space.nodes[1].capacity, null)
    assert.equal(space.disk.used, 0)
    assert.equal((await fetch(url + '/worker/quota/1', { method: 'POST' })).status, 403)
  } else {
    assert.equal(space.nodes[1].capacity.cpu, 2)
    assert(space.nodes[1].capacity.load > space.nodes[2].capacity.load)
  }
  assert(!JSON.stringify(space).includes(key))
  const config = {
    cover: 1,
    name: 'world',
    version: '1.21.1',
    loader: 'Paper',
    mods: [],
    ram: 8,
    cpu: 4,
    settings: Object.fromEntries(
      Object.values(schema).flatMap((g) => Object.entries(g).map(([k, v]) => [k, v[1]])),
    ),
  }
  const save = { owner: 1, config }
  await post('servers', save, 400)
  db.exec('INSERT INTO wallets(owner,cents) VALUES(1,2700)')
  if (remoteStorage) {
    const used = storage(worker).HOSTED_STORAGE + '/1/used'
    writeFileSync(used, '5000000000')
    await post('servers', save, 400)
    assert.equal((await post('workspace')).users[0].balance, 2700)
    unlinkSync(used)
    const temp = await post('servers', save)
    await post('servers/' + temp.id + '/delete', {})
    db.exec('UPDATE wallets SET cents=2700 WHERE owner=1')
  }
  const { id } = await post('servers', save)
  assert.equal((await post('workspace')).users[0].balance, 1700)
  config.loader = 'Fabric'
  await post('servers', { id, ...save }, 400)
  config.loader = 'Paper'
  config.name = 'edited'
  await post('servers', { id, ...save })
  assert.equal((await post('workspace')).users[0].balance, 1700)
  await post('servers/' + id + '/start', { eula: true })
  assert.equal((await post('workspace')).users[0].balance, 1700)
  assert(!existsSync(busy + '/running'))
  assert(existsSync(worker + '/running') && !existsSync(panel + '/running'))
  assert(readFileSync(worker + '/arguments', 'utf8').includes('ACCEPTS_TRANSFERS=true'))
  db.exec('UPDATE placement SET tick=unixepoch()-12')
  await post('servers/' + id + '/stop', {})
  const after = await post('workspace')
  assert(after.users[0].balance <= 1690 && after.users[0].balance >= 1688)
  assert.equal(after.servers[0].node, 2)
  writeFileSync(worker + '/disk', '1000000')
  await post('servers/' + id + '/start', { eula: true }, 400)
  assert(!existsSync(worker + '/running') && !existsSync(busy + '/running'))
  unlinkSync(worker + '/disk')
  await post('servers/' + id + '/start', { eula: true })
  db.exec('UPDATE wallets SET cents=1;UPDATE placement SET tick=unixepoch()-12')
  for (let i = 0; i < 75 && existsSync(worker + '/running'); i++) await wait(250)
  assert(!existsSync(worker + '/running'))
  assert.equal((await post('workspace')).users[0].balance, 0)
  db.exec('UPDATE wallets SET cents=3000 WHERE owner=1')
  await post('nodes', { id: 0, enabled: false })
  const second = await post('servers', save)
  const requestStart = async (id) => {
    const r = await fetch('http://127.0.0.1:19283/api/servers/' + id + '/start', {
      method: 'POST',
      headers: { cookie, 'content-type': 'application/json', 'x-hosted': '1' },
      body: JSON.stringify({ eula: true }),
    })
    return r.status
  }
  assert.deepEqual((await Promise.all([requestStart(id), requestStart(second.id)])).sort(), [200, 400])
  assert(!existsSync(busy + '/running'))
  db.close()
  console.log('Worker authentication, placement, billing and zero balance shutdown passed')
} finally {
  for (const p of processes) p.kill()
}
