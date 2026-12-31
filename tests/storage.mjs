// Test double for an isolated, shared quota mount. Never injected into the real panel.
import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
mkdirSync('.cache', { recursive: true })
const root = resolve(mkdtempSync('.cache/quota-'))
for (const id of [1, 2, 3]) mkdirSync(root + '/' + id)
export function storage(cwd) {
  writeFileSync(
    cwd + '/df',
    `#!/bin/sh
for p do :; done
if test "$p" = data; then
  echo "ext4 20000000000 0 $(cat disk 2>/dev/null || echo 12000000000) /"
elif test -f unsupported; then
  echo "overlay 9000000000 0 9000000000 /"
else
  used=$(cat "$p/used" 2>/dev/null || echo 0)
  echo "nfs4 5000000000 $used $((5000000000-used)) $p"
fi
`,
    { mode: 0o700 },
  )
  return { HOSTED_STORAGE: root, PATH: resolve(cwd) + ':' + process.env.PATH }
}
