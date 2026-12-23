import { expect, test, type Locator, type Page } from '@playwright/test'

/**
 * Adding several library threats at once from the "Add threat" dialog: ticks
 * survive a search, each threat keeps its own severity, a threat already on
 * the component is not offered or added again, and after a failed request a
 * retry sends only the threat that failed.
 *
 * Runs against the seeded compose stack (e2e/global-setup.ts) on the KMS
 * component of "Sample AWS SaaS Tenant Isolation". The threats it adds are
 * deleted after each test.
 */

const API_URL = process.env.E2E_API_URL ?? 'http://localhost:8000'
const SAMPLE_MODEL = 'Sample AWS SaaS Tenant Isolation'
const CREATE_THREAT_URL = /\/api\/threats\/$/

interface CreatedThreat {
  id: number
  threatNameDisplay: string
}

let created: CreatedThreat[]

test.beforeEach(async ({ page }) => {
  created = []
  page.on('response', async (response) => {
    if (response.request().method() === 'POST' && CREATE_THREAT_URL.test(response.url()) && response.ok()) {
      created.push((await response.json()) as CreatedThreat)
    }
  })
  await page.goto('/threat-models')
  await page.getByText(SAMPLE_MODEL).first().click()
  await page.getByRole('tab', { name: /Threat Analysis/ }).click()
  await page.locator('[data-tree-key^="component-"]', { hasText: 'KMS' }).first().click()
})

test.afterEach(async ({ page }) => {
  const accessToken = await page.evaluate(() => localStorage.getItem('precogly_access_token'))
  for (const threat of created) {
    await page.request.delete(`${API_URL}/api/threats/${threat.id}/`, {
      headers: { Authorization: `Bearer ${accessToken}` },
    })
  }
})

async function openAddThreat(page: Page): Promise<Locator> {
  await page.getByRole('button', { name: 'Add', exact: true }).nth(1).click()
  const dialog = page.getByRole('dialog', { name: 'Add threat' })
  await expect(dialog).toBeVisible()
  return dialog
}

function threatRow(page: Page, threatName: string): Locator {
  return page.locator('[data-threat-number]', { hasText: threatName })
}

test('ticked threats survive a search and are added together, each with its own severity', async ({ page }) => {
  const dialog = await openAddThreat(page)
  await dialog.getByLabel('Show all').click()
  await expect(dialog.getByRole('button', { name: 'Add threat' })).toBeDisabled()

  const search = dialog.getByPlaceholder('Search threats')
  await search.fill('S3 Bucket Public')
  await dialog.getByRole('checkbox', { name: 'S3 Bucket Public Exposure' }).press('Space')
  await expect(dialog.getByRole('button', { name: 'Add threat' })).toBeEnabled()

  // The first tick is hidden by this search, but stays selected and listed.
  await search.fill('WAF Rule')
  await dialog.getByRole('checkbox', { name: 'WAF Rule Bypass' }).click()
  await dialog.getByLabel('Severity of WAF Rule Bypass').click()
  await page.getByRole('option', { name: 'Critical' }).click()
  await expect(dialog.getByLabel('Severity of S3 Bucket Public Exposure')).toContainText('Medium')

  // A third one, taken back from the list of selected threats.
  await search.fill('S3 Data')
  await dialog.getByRole('checkbox', { name: 'S3 Data Deletion' }).click()
  await expect(dialog.getByRole('button', { name: 'Add 3 threats' })).toBeEnabled()
  await dialog.getByRole('button', { name: 'Remove S3 Data Deletion' }).click()
  await expect(dialog.getByRole('checkbox', { name: 'S3 Data Deletion' })).not.toBeChecked()

  await dialog.getByRole('button', { name: 'Add 2 threats' }).click()
  await expect(dialog).toBeHidden()
  await expect(threatRow(page, 'S3 Bucket Public Exposure')).toHaveCount(1)
  await expect(threatRow(page, 'WAF Rule Bypass')).toHaveCount(1)
  expect(created).toMatchObject([
    { threatNameDisplay: 'S3 Bucket Public Exposure', rating: { level: 'medium' } },
    { threatNameDisplay: 'WAF Rule Bypass', rating: { level: 'critical' } },
  ])

  // Both are on the component now, so neither is offered again.
  await openAddThreat(page)
  await dialog.getByLabel('Show all').click()
  await expect(dialog.getByRole('checkbox', { name: 'S3 Data Deletion' })).toBeVisible()
  await expect(dialog.getByRole('checkbox', { name: 'S3 Bucket Public Exposure' })).toHaveCount(0)
  await expect(dialog.getByRole('checkbox', { name: 'WAF Rule Bypass' })).toHaveCount(0)
})

test('a threat that fails stays selected and a retry adds only that one', async ({ page }) => {
  let createCount = 0
  await page.route(CREATE_THREAT_URL, async (route) => {
    if (route.request().method() !== 'POST') return route.continue()
    createCount += 1
    if (createCount === 2) return route.fulfill({ status: 500, json: { detail: 'broken for this test' } })
    return route.continue()
  })

  const dialog = await openAddThreat(page)
  await dialog.getByLabel('Show all').click()
  for (const name of ['S3 Bucket Public Exposure', 'S3 Data Deletion', 'WAF Rule Bypass']) {
    await dialog.getByRole('checkbox', { name }).click()
  }
  await dialog.getByRole('button', { name: 'Add 3 threats' }).click()

  await expect(dialog.getByRole('alert')).toContainText('1 threat could not be added')
  await expect(dialog.getByRole('checkbox', { name: 'S3 Data Deletion' })).toBeChecked()
  await expect(dialog.getByTestId('selected-threats').getByRole('listitem')).toHaveCount(1)

  // Removing the failed one takes the message away.
  await dialog.getByRole('button', { name: 'Remove S3 Data Deletion' }).click()
  await expect(dialog.getByRole('alert')).toHaveCount(0)
  await dialog.getByRole('checkbox', { name: 'S3 Data Deletion' }).click()

  await dialog.getByRole('button', { name: 'Add threat' }).click()
  await expect(dialog).toBeHidden()
  expect(createCount).toBe(4)
  for (const name of ['S3 Bucket Public Exposure', 'S3 Data Deletion', 'WAF Rule Bypass']) {
    await expect(threatRow(page, name)).toHaveCount(1)
  }
})

test('offline, the add fails at once and the dialog can be closed', async ({ page, context }) => {
  const dialog = await openAddThreat(page)
  await dialog.getByLabel('Show all').click()
  await dialog.getByRole('checkbox', { name: 'S3 Data Deletion' }).click()
  await dialog.getByRole('checkbox', { name: 'WAF Rule Bypass' }).click()

  await context.setOffline(true)
  await dialog.getByRole('button', { name: 'Add 2 threats' }).click()
  await expect(dialog.getByRole('alert')).toContainText('2 threats could not be added')
  await expect(dialog.getByRole('button', { name: 'Add 2 threats' })).toBeEnabled()
  await page.keyboard.press('Escape')
  await expect(dialog).toBeHidden()
})

test('with the server down the dialog and its ticks stay, ready for a retry', async ({ page }) => {
  const dialog = await openAddThreat(page)
  await dialog.getByLabel('Show all').click()
  await dialog.getByRole('checkbox', { name: 'S3 Data Deletion' }).click()
  await dialog.getByRole('checkbox', { name: 'WAF Rule Bypass' }).click()

  await page.route('**/api/**', (route) => route.fulfill({ status: 502 }))
  await dialog.getByRole('button', { name: 'Add 2 threats' }).click()
  await expect(dialog.getByRole('alert')).toContainText('2 threats could not be added')
  // Long enough for a refresh to fail twice and replace the page, were there one.
  await page.waitForTimeout(3_000)
  await page.unroute('**/api/**')

  await dialog.getByRole('button', { name: 'Add 2 threats' }).click()
  await expect(dialog).toBeHidden()
  await expect(threatRow(page, 'S3 Data Deletion')).toHaveCount(1)
  await expect(threatRow(page, 'WAF Rule Bypass')).toHaveCount(1)
})

test('a ticked threat drops out when the target changes to one that already has it', async ({ page }) => {
  const dialog = await openAddThreat(page)
  const targetPicker = dialog.getByRole('combobox').filter({ hasText: /selected|Add a target/ })

  // With no target the whole library is offered, KMS's own threats included.
  await dialog.getByRole('button', { name: 'Remove KMS' }).click()
  await dialog.getByRole('checkbox', { name: 'KMS Key Rotation Not Enabled' }).click()
  await dialog.getByRole('checkbox', { name: 'WAF Rule Bypass' }).click()
  await expect(dialog.getByRole('button', { name: 'Add 2 threats' })).toBeDisabled()

  await targetPicker.click()
  await page.getByRole('option', { name: /^KMS/ }).click()
  await page.keyboard.press('Escape')
  await expect(dialog.getByTestId('selected-threats').getByRole('listitem')).toHaveCount(1)
  await expect(dialog.getByTestId('selected-threats')).toContainText('WAF Rule Bypass')
  await expect(dialog.getByRole('button', { name: 'Add threat' })).toBeEnabled()
})

test('ranked threats start at their own suggested severity', async ({ page }) => {
  // The seed has no AI provider, so both AI answers are stubbed.
  const suggestion = { threatDescription: '', defaultLevel: 'medium', rationale: 'Why.', taxonomy: [], source: { qualifiedSlug: '', packName: null } }
  await page.route('**/api/threats/ai_availability/**', (route) => route.fulfill({ json: { available: true, reason: null } }))
  await page.route('**/api/threats/suggest/', (route) =>
    route.fulfill({
      json: {
        targetType: 'component',
        targetId: 1,
        suggestions: [
          { ...suggestion, threatLibrary: 900001, threatName: 'Ranked first', suggestedSeverity: 'critical' },
          { ...suggestion, threatLibrary: 900002, threatName: 'Ranked second', suggestedSeverity: 'low' },
        ],
      },
    })
  )
  await page.reload()
  await page.locator('[data-tree-key^="component-"]', { hasText: 'KMS' }).first().click()

  const dialog = await openAddThreat(page)
  await dialog.getByRole('button', { name: 'Rank' }).click()
  await dialog.getByRole('checkbox', { name: /Ranked first/ }).click()
  await dialog.getByRole('checkbox', { name: /Ranked second/ }).click()
  await expect(dialog.getByLabel('Severity of Ranked first')).toContainText('Critical')
  await expect(dialog.getByLabel('Severity of Ranked second')).toContainText('Low')
  await expect(dialog.getByRole('button', { name: 'Add 2 threats' })).toBeEnabled()
})
