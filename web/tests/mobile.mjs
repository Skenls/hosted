import { webkit } from 'playwright'
import assert from 'node:assert/strict'
import { mkdirSync } from 'node:fs'

mkdirSync('.cache/mobile', { recursive: true })
const browser = await webkit.launch({ executablePath: process.env.WEBKIT })
try {
  const page = await browser.newPage({
    viewport: { width: 320, height: 844 },
    hasTouch: true,
    isMobile: true,
    deviceScaleFactor: 3,
  })
  page.setDefaultTimeout(5000)
  const errors = []
  page.on('pageerror', (e) => errors.push(e.message))
  await page.route('**/api/workspace*', (route) => route.fulfill({ json: { setup: false } }))
  const dialog = page.getByRole('dialog')
  const tap = (name, root = page) => root.getByRole('button', { name, exact: true }).tap()
  const check = async (label) => {
    const problems = await page.evaluate(() => {
      const broken = []
      const list = document.querySelector('dialog[open]')
        ? '.modal,.scroll,.sections,.footer,.entry'
        : '.bar,nav,nav button,.tools,.tools button,.tile,.values,.mobileMode'
      for (const e of document.querySelectorAll(list)) {
        const rect = e.getBoundingClientRect()
        if (rect.x < -1 || rect.right > innerWidth + 1 || e.scrollWidth > e.clientWidth + 1)
          broken.push(e.className + ' ' + e.textContent.slice(0, 20))
      }
      const tiles = [...document.querySelectorAll('.stack .tile')].map((e) => e.getBoundingClientRect())
      if (!tiles.length || document.documentElement.scrollWidth > innerWidth) broken.push('viewport')
      for (const [i, t] of tiles.entries())
        if (
          tiles
            .slice(i + 1)
            .some((v) => t.bottom > v.top && t.top < v.bottom && t.right > v.left && t.left < v.right)
        )
          broken.push('overlap')
      return broken
    })
    await page.screenshot({ path: '.cache/mobile/' + label + '.png', scale: 'css' })
    assert.deepEqual(problems, [], label + ' ' + problems)
  }
  await page.goto(process.env.PANEL_URL || 'http://localhost:5173/')
  await page.locator('.stack').waitFor()
  await tap('Виджеты')
  await tap('Часы', dialog)
  await tap('Закрыть')
  const coords = { s1: { x: 650, y: 40 }, ram: { x: 0, y: 0 } }
  await page.evaluate((positions) => {
    const d = JSON.parse(localStorage.getItem('hosted-demo'))
    d.layout.positions = positions
    localStorage.setItem('hosted-demo', JSON.stringify(d))
  }, coords)
  await page.reload()
  for (const width of [320, 375, 390, 430, 844, 980]) {
    await page.setViewportSize({ width, height: width > 500 ? 390 : 844 })
    await page.locator('.stack .clock').waitFor()
    await page.evaluate(() => document.fonts.ready)
    await check('home-' + width)
    for (const name of ['Ядра', 'Создать ядро', 'Виджеты', 'Меню Oak Valley', 'Frost Peak Forge 1.20.1']) {
      if (name.startsWith('Frost')) await page.getByText('Frost Peak', { exact: true }).tap()
      else await tap(name)
      await dialog.waitFor()
      if (name === 'Создать ядро') await dialog.getByText('Название', { exact: true }).waitFor()
      await check(name + '-' + width)
      await tap('Закрыть')
    }
    await tap('Холст')
    await tap('Увеличить')
    await tap('Список')
    assert.deepEqual(
      await page.evaluate(() => JSON.parse(localStorage.getItem('hosted-demo')).layout.positions),
      coords,
    )
  }
  assert.deepEqual(errors, [])
  console.log('WebKit touch, dialogs, tiles and saved positions passed')
} finally {
  await browser.close()
}
