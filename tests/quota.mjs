// Linux only. Requires a dedicated empty test filesystem, never an account path.
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdirSync, readdirSync, realpathSync, rmdirSync, unlinkSync } from 'node:fs'
import { open } from 'node:fs/promises'
import { resolve } from 'node:path'

const root = resolve('.cache/quota-test')
assert.equal(process.platform, 'linux')
assert.equal(process.env.HOSTED_EMPTY_QUOTA_TEST, 'yes')
assert.equal(realpathSync(root), root)
assert(readdirSync(root).every((f) => f === 'lost+found'))
const [kind, size, free, target] = execFileSync('df', ['-B1', '--output=fstype,size,avail,target', root], {
  encoding: 'utf8',
}).trim().split('\n').at(-1).trim().split(/\s+/)
assert.equal(target, root)
assert(['ext4', 'nfs4'].includes(kind))
assert(Number(size) <= 5_000_000_000 && Number(free) > 4_000_000_000)
const chunk = Buffer.alloc(1_000_000, 42)
async function fill(dir) {
  const file = await open(dir + '/blocks', 'wx')
  try {
    for (let i = 0; i < 2600; i++) await file.writeFile(chunk)
    await file.sync()
    return true
  } catch (e) {
    if (!['ENOSPC', 'EDQUOT'].includes(e.code)) throw e
    return false
  } finally {
    await file.close()
  }
}
const dirs = [root + '/world-a', root + '/world-b']
for (const d of dirs) mkdirSync(d)
try {
  const results = await Promise.allSettled(dirs.map(fill))
  for (const r of results) if (r.status === 'rejected') throw r.reason
  assert(results.some((r) => !r.value), 'Two writers exceeded the shared limit')
  console.log('Concurrent writes hit the filesystem limit')
} finally {
  for (const d of dirs) {
    unlinkSync(d + '/blocks')
    rmdirSync(d)
  }
}
