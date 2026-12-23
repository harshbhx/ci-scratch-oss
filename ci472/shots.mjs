import { chromium } from '@playwright/test'
import fs from 'node:fs'
const side = process.argv[2]
const branch = side === 'branch'
fs.mkdirSync('shots', { recursive: true })
const browser = await chromium.launch()
const errors = []
async function open(extra = {}) {
  const context = await browser.newContext({ baseURL: 'http://localhost:5173', storageState: 'e2e/.auth/signed-in.json', viewport: { width: 1280, height: 900 }, ...extra })
  const page = await context.newPage()
  page.on('console', (m) => m.type() === 'error' && errors.push(m.text().slice(0, 300)))
  page.on('pageerror', (e) => errors.push('PAGEERROR ' + e.message))
  await page.goto('/threat-models')
  await page.getByText('Sample AWS SaaS Tenant Isolation').first().click()
  await page.getByRole('tab', { name: /Threat Analysis/ }).click()
  await page.locator('[data-tree-key^="component-"]', { hasText: 'KMS' }).first().click()
  await page.waitForTimeout(1000)
  return { context, page }
}
const add = async (page) => {
  await page.getByRole('button', { name: 'Add', exact: true }).nth(1).click()
  await page.getByLabel('Show all').click()
  await page.waitForTimeout(800)
}
const shot = async (page, name) => { await page.waitForTimeout(400); await page.screenshot({ path: `shots/${side}-${name}.png` }) }
const dialogOf = (page) => page.getByRole('dialog', { name: 'Add threat' })

if (!branch) {
  const { page } = await open()
  await shot(page, '0-screen')
  await add(page)
  await shot(page, '1-open')
  await page.getByRole('button', { name: 'S3 Bucket Public Exposure' }).click()
  await page.getByRole('button', { name: 'S3 Data Deletion' }).click()
  await shot(page, '2-second-click-replaces-first')
} else {
  const { context, page } = await open({ recordVideo: { dir: 'shots/video', size: { width: 1280, height: 900 } } })
  const d = dialogOf(page)
  await add(page)
  await shot(page, '1-open')
  await d.getByRole('checkbox', { name: 'S3 Bucket Public Exposure' }).click()
  await page.waitForTimeout(500)
  await shot(page, '2-one-ticked')
  await d.getByRole('checkbox', { name: 'S3 Data Deletion' }).click()
  await d.getByPlaceholder('Search threats').pressSequentially('waf rule', { delay: 60 })
  await d.getByRole('checkbox', { name: 'WAF Rule Bypass' }).click()
  await d.getByLabel('Severity of WAF Rule Bypass').click()
  await page.getByRole('option', { name: 'High' }).click()
  await shot(page, '3-three-ticked-while-searching')
  await d.getByPlaceholder('Search threats').fill('')
  await d.getByPlaceholder('Search threats').focus()
  await page.keyboard.press('Tab'); await page.keyboard.press('Tab'); await page.keyboard.press('Tab')
  await page.keyboard.press('Tab')
  await shot(page, '4-keyboard-focus')
  await page.route(/\/api\/threats\/$/, async (r) => { await new Promise((x) => setTimeout(x, 700)); await r.continue() })
  await d.getByRole('button', { name: 'Add 3 threats' }).click()
  await page.waitForTimeout(300)
  await page.screenshot({ path: 'shots/branch-5-saving.png' })
  await page.keyboard.press('Escape')
  await page.waitForTimeout(300)
  console.log('dialog still open after Escape while saving:', await d.isVisible())
  await d.waitFor({ state: 'hidden', timeout: 15000 })
  await page.waitForTimeout(1500)
  await shot(page, '6-added')
  await page.unrouteAll()
  await context.close()

  // Partial failure
  const second = await open()
  let n = 0
  await second.page.route(/\/api\/threats\/$/, (r) => (r.request().method() === 'POST' && ++n % 2 === 0 ? r.fulfill({ status: 500, json: {} }) : r.continue()))
  await add(second.page)
  const d2 = dialogOf(second.page)
  for (const name of ['RDS Instance Public Exposure', 'RDS Snapshot Data Leak', 'RDS Credential Compromise', 'S3 Object Tampering']) await d2.getByRole('checkbox', { name }).click()
  await d2.getByRole('button', { name: 'Add 4 threats' }).click()
  await d2.getByRole('alert').waitFor()
  await second.page.waitForTimeout(1000)
  await shot(second.page, '7-some-failed')
  await second.context.close()

  // Ranked list, with both AI answers stubbed
  const ranked = await open()
  const lib = await ranked.page.evaluate(async () => (await (await fetch('/api/threat-library/', { headers: { Authorization: `Bearer ${localStorage.getItem('precogly_access_token')}` } })).json()))
  const pick = (name, suggestedSeverity, rationale) => ({ threatLibrary: lib.find((t) => t.name === name).id, threatName: name, threatDescription: '', defaultLevel: 'medium', suggestedSeverity, rationale, taxonomy: [], source: { qualifiedSlug: '', packName: 'Demo AWS' } })
  await ranked.page.route('**/api/threats/ai_availability/**', (r) => r.fulfill({ json: { available: true, reason: null } }))
  await ranked.page.route('**/api/threats/suggest/', (r) => r.fulfill({ json: { targetType: 'component', targetId: 1, suggestions: [pick('RDS Unencrypted Data at Rest', 'high', 'Stubbed reason for the picture.'), pick('Replay Attack', 'low', 'Stubbed reason for the picture.')] } }))
  await ranked.page.reload()
  await ranked.page.locator('[data-tree-key^="component-"]', { hasText: 'KMS' }).first().click()
  await ranked.page.getByRole('button', { name: 'Add', exact: true }).nth(1).click()
  const dr = dialogOf(ranked.page)
  await dr.getByRole('button', { name: 'Rank' }).click()
  await dr.getByRole('checkbox', { name: /RDS Unencrypted/ }).click()
  await dr.getByRole('checkbox', { name: /Replay/ }).click()
  await shot(ranked.page, '10-ranked')
  await ranked.context.close()

  // Many at once, dark, small window; then what is offered again (page size question)
  const third = await open({ colorScheme: 'dark', viewport: { width: 1280, height: 720 } })
  await add(third.page)
  const d3 = dialogOf(third.page)
  const boxes = d3.locator('label').getByRole('checkbox')
  const total = await boxes.count()
  for (let i = 0; i < total; i += 1) await boxes.nth(i).click()
  await shot(third.page, '8-many-ticked')
  const started = Date.now()
  const label = await d3.getByRole('button', { name: /^Add \d+ threats$/ }).textContent()
  await d3.getByRole('button', { name: /^Add \d+ threats$/ }).click()
  await d3.waitFor({ state: 'hidden', timeout: 60000 })
  console.log('rows offered', total, '| button', label, '| ms', Date.now() - started)
  await third.page.waitForTimeout(2000)
  await add(third.page)
  console.log('rows offered again after adding all:', await d3.locator('label').getByRole('checkbox').count())
  await shot(third.page, '9-offered-again')

  // Does the API refuse a duplicate?
  const token = await third.page.evaluate(() => localStorage.getItem('precogly_access_token'))
  const headers = { Authorization: `Bearer ${token}` }
  const list = await (await third.page.request.get('/api/threats/?search=S3 Object&page_size=5', { headers })).json()
  const first = list.results.find((t) => t.threatLibrary && t.targets.length)
  const again = await third.page.request.post('/api/threats/', { headers, data: { threatModel: first.threatModel, threatLibrary: first.threatLibrary, targets: first.targets.map(({ type, id }) => ({ type, id })) } })
  console.log('same threat, same target posted again:', again.status())
}
console.log('console errors:', JSON.stringify([...new Set(errors)], null, 1))
await browser.close()
