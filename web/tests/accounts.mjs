import { storage } from '../../tests/storage.mjs'
import { chromium, webkit } from 'playwright'
import { spawn, execFileSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, symlinkSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import assert from 'node:assert/strict'
mkdirSync('.cache', { recursive: true })
const cwd = mkdtempSync('.cache/ui-')
symlinkSync(resolve('web'), cwd + '/web')
writeFileSync(cwd+'/docker',`#!/bin/sh
if test "$1" = info; then echo '8 16746020864';fi
`,{mode:0o700})
const proc = spawn(resolve('target/debug/hosted'), [], {
  cwd,
  env: {
    ...process.env,...storage(cwd),
    BILLING: 'false',
    LARP_KEY: '',
    BIND: '127.0.0.1:18475',
    REDIS_URL: 'redis://127.0.0.1:6381/13',
  },
  stdio: ['ignore', 'pipe', 'inherit'],
})
const mobile = !!process.env.WEBKIT
const browser = await (mobile ? webkit : chromium).launch({ executablePath: process.env.WEBKIT || process.env.CHROMIUM })
const viewport = mobile ? { width: 320, height: 844 } : { width: 1344, height: 900 }
const page = await browser.newPage({ viewport, isMobile: mobile, hasTouch: mobile })
page.setDefaultTimeout(5000)
page.on('pageerror', console.log)
const click = (name, root = page) => {
  const button = root.getByRole('button', { name, exact: true })
  return mobile ? button.tap() : button.click()
}
const modal = page.getByRole('dialog')
const pass = crypto.randomUUID()
async function login(username) {
  await page.locator('input[name=login]').fill(username)
  await page.locator('input[name=password]').fill(pass)
}
try {
  await new Promise((ok, fail) => {
    proc.stdout.once('data', ok)
    proc.once('exit', () => fail(new Error('API did not start')))
    proc.once('error', fail)
  })
  const home = await page.goto('http://127.0.0.1:18475/')
  assert.equal(home.headers()['cache-control'], 'no-store')
  const bundle = await page.locator('script[type=module]').getAttribute('src')
  const resource = await page.request.get(new URL(bundle, page.url()).href)
  assert.match(resource.headers()['cache-control'], /immutable/)
  const session = await page.request.get(new URL('/api/workspace',page.url()).href)
  assert.equal(session.headers()['cache-control'], 'no-store')
  await page.waitForTimeout(300)
  await click('Войти')
  await login('operator')
  await click('Создать и войти')
  await page.getByText('Создать первое ядро').waitFor()

  await click('Пользователи')
  await click('Игровые узлы')
  await page.getByRole('heading', { name: 'Сервер панели' }).waitFor()
  for (const width of [1440, 820, 320, 375, 390, 430]) {
    await page.setViewportSize({ width, height: 844 })
    await page.waitForTimeout(200)
    await page.screenshot({ path: '.cache/fleet-' + width + '.png' })
    assert(await page.locator('nav').evaluate((el) => el.scrollWidth <= el.clientWidth))
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth))
  }
  await page.setViewportSize(viewport)
  await click('Подключить узел')
  await modal.getByLabel('Ключ узла').waitFor()
  await page.keyboard.press('Escape')
  const moves = []
  const fixture = await (await page.request.get('http://127.0.0.1:18475/api/workspace')).json()
  await page.route('**/api/workspace*', async (route) => {
    const data = structuredClone(fixture)
    data.nodes.push({ ...data.nodes[0], id: 5, url: 'https://example.test', capacity: { ...data.nodes[0].capacity, swap_enabled: true, swap_total: 4096, swap_free: 4076, physical_budget: 925, swap_budget: 3820, ram: 3.75, cpu: 2 } })
    data.fleet = [
      {
        id: 14,
        port: 25578,
        name: 'Летняя долина',
        owner: 'alex',
        node: 0,
        ram: 2,
        cpu: 1,
        cover: 0,
        stats: { state: 'on', players: 2, memory: 700, cpu: 36 },
      },
    ]
    await route.fulfill({ json: data })
  })
  await page.route('**/api/migrate', (route) => {
    moves.push(route.request().postDataJSON())
    return route.fulfill({ json: { ok: true } })
  })
  await page.reload()
  await page.getByRole('button', { name: /example.test/ }).click()
  await page.getByText(/Swap:.*бюджет RAM 925 МБ/).waitFor()
  await page.getByRole('button', { name: /Сервер панели/ }).click()
  for (const action of ['Перенести', 'Перенести все']) {
    await click(action)
    if (action === 'Перенести') {
      await page.setViewportSize({ width: 375, height: 844 })
      await page.screenshot({ path: '.cache/fleet-move.png', fullPage: true })
      assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth))
    }
    await click('Начать перенос')
    await page.locator('.move').waitFor({ state: 'hidden' })
  }
  assert.deepEqual(moves, [
    { id: 14, source: 0, target: 5 },
    { source: 0, target: 5 },
  ])
  await page.unroute('**/api/workspace*')
  await page.unroute('**/api/migrate')
  await page.setViewportSize(viewport)
  await click('Рабочий стол')
  await click('Пользователи')
  await click('Добавить пользователя')
  await login('test314')
  await click('Сохранить')
  await modal.waitFor({ state: 'hidden' })
  await click('Пользователи')
  await page.locator('.identity').filter({ hasText: 'test314' }).click()
  await page.locator('h1').filter({ hasText: 'test314' }).waitFor()
  await click('Создать первое ядро')
  await page.getByPlaceholder('Например, Берёзовая роща').fill('Лесной берег')
  const versions = page.getByLabel('Версия Minecraft')
  assert((await versions.locator('option').count()) >= 100)
  await versions.selectOption('1.0')
  assert.equal(await modal.getByText('Рекомендуемое').count(), 0)
  await versions.selectOption('1.21.1')
  await modal.getByText('Рекомендуемое').waitFor()
  await modal.getByText('Модовое').click()
  await click('Сервер', modal)
  const online = page.getByLabel(/Проверять аккаунт/)
  assert(await online.isChecked())
  await online.uncheck()
  await modal.getByText(/Без проверки аккаунта/).waitFor()
  await click('Мир', modal)
  await page.getByLabel('Сид мира').fill('432101')
  await click('Разрешённые команды', modal)
  await page.getByRole('checkbox', { name: /^\/tp/ }).check()
  await page.screenshot({ path: '.cache/commands.png' })
  await click('Моды', modal)
  assert.equal(await page.locator('input[type=file]').count(), 1)
  mkdirSync(cwd + '/META-INF')
  writeFileSync(cwd + '/META-INF/MANIFEST.MF', 'Manifest-Version: 1.0\r\n\r\n')
  execFileSync('zip', ['-q', 'fixture.jar', 'META-INF/MANIFEST.MF'], { cwd })
  await page.locator('input[type=file]').setInputFiles(resolve(cwd, 'fixture.jar'))
  await click('Создать ядро', modal)
  await page.getByText('Лесной берег').waitFor()
  await click('operator')
  await click('Выйти')
  await click('Войти')
  await login('test314')
  await click('Войти', modal)
  await page.getByText('Лесной берег').waitFor()
  assert.equal(await page.getByText('Пользователи').count(), 0)
  await page.getByText('Лесной берег').click()
  await click('Мир', modal)
  assert.equal(await page.getByLabel('Сид мира').count(), 0)
  await click('Сборка', modal)
  assert.equal(await page.getByLabel('Версия Minecraft').count(), 0)
  await click('Разрешённые команды', modal)
  assert(await page.getByRole('checkbox', { name: /^\/tp/ }).isChecked())
  await click('Моды', modal)
  assert.equal(await page.locator('input[type=file]').count(), 0)
  await modal.getByText('fixture.jar').waitFor()
  await click('CurseForge', modal)
  await page.getByText(/ещё не подключил CurseForge/).waitFor()
  await page.keyboard.press('Escape')
  await click('Запустить Лесной берег')
  assert(!(await page.locator('input[required]').isChecked()))
  await page.keyboard.press('Escape')
  await click('test314')
  await click('Выйти')
  await click('Войти')
  await click('Создать аккаунт')
  await login('signup')
  await click('Зарегистрироваться')
  await click('signup')
  await modal.getByText('Баланс').click()
  await modal.getByText(/Владелец панели отключил/).waitFor()
  console.log('Real UI / API / Redis / SQLite passed')
} catch (e) {
  await page.screenshot({path:'.cache/accounts-error.png'})
  console.error(e.message)
  process.exitCode = 1
} finally {
  await browser.close()
  proc.kill()
}
