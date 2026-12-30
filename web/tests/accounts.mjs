import { chromium } from 'playwright'
import { spawn, execFileSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, symlinkSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import assert from 'node:assert/strict'
mkdirSync('.cache', { recursive: true })
const cwd = mkdtempSync('.cache/ui-')
symlinkSync(resolve('web'), cwd + '/web')
const proc = spawn(resolve('target/debug/hosted'), [], {
  cwd,
  env: {
    ...process.env,
    BILLING: 'false',
    LARP_KEY: '',
    BIND: '127.0.0.1:18475',
    REDIS_URL: 'redis://127.0.0.1:6381/13',
  },
  stdio: ['ignore', 'pipe', 'inherit'],
})
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM })
const page = await browser.newPage({ viewport: { width: 1344, height: 900 } })
page.setDefaultTimeout(5000)
page.on('pageerror', console.log)
const click = (name, root = page) => root.getByRole('button', { name, exact: true }).click()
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
  await page.goto('http://127.0.0.1:18475/')
  await page.waitForTimeout(300)
  await click('Войти')
  await login('operator')
  await click('Создать и войти')
  await page.getByText('Создать первое ядро').waitFor()

  await click('Пользователи')
  await click('Игровые узлы')
  await modal.getByText('Сервер панели').waitFor()
  await page.keyboard.press('Escape')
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
  assert.equal(await page.getByLabel('Сид мира').inputValue(), '432101')
  await click('Моды', modal)
  assert.equal(await page.locator('input[type=file]').count(), 0)
  await modal.getByText('fixture.jar').waitFor()
  await click('CurseForge', modal)
  await page.getByText(/CURSEFORGE_API_KEY/).waitFor()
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
  console.error(e.message)
  process.exitCode = 1
} finally {
  await browser.close()
  proc.kill()
}
