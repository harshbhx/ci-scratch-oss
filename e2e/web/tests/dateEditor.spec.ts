import {expect, test, type Page} from '@playwright/test';
import {execFileSync} from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import {rpc} from './rpc';

const variant = process.env.VARIANT ?? 'unknown';
const out = path.resolve(process.env.OUT ?? 'app-out', variant);
fs.mkdirSync(out, {recursive: true});
const sqliteFile = path.resolve(import.meta.dirname, '../.runtime/date-editor.sqlite');

const mysql = (sql: string) =>
    execFileSync(
        'mysql',
        ['-h127.0.0.1', '-P43306', '-uroot', '-ptabularis-e2e', '-N', '-B', 'tabularis_e2e', '-e', sql],
        {encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe']},
    ).trim();
const sqlite = (sql: string) => execFileSync('sqlite3', [sqliteFile, sql], {encoding: 'utf8'}).trim();

interface Step {
    step: string;
    start: string;
    expected: string;
    editorValue: string;
    pending: boolean;
    database: string;
    gridAfterRerun: string;
}
const steps: Step[] = [];
const notes: string[] = [];

async function open(page: Page, params: Record<string, unknown>, name: string) {
    await page.addLocatorHandler(
        page.getByRole('button', {name: 'Dismiss', exact: true}),
        async (dismiss) => dismiss.click(),
    );
    page.on('console', (m) => m.type() === 'error' && notes.push(`console: ${m.text()}`));
    await page.goto('/connections');
    const connection = await rpc<{id: string}>(page, 'save_connection', {
        name,
        params: {...params, save_in_keychain: false},
        environment: 'development',
    });
    await page.goto(`/connections/${connection.id}/editor`);
    await expect.poll(() => page.evaluate(() => Boolean(window.__e2e_editor))).toBe(true);
    await page.evaluate(() => window.__e2e_editor.setValue('SELECT * FROM t;'));
}

const cell = (page: Page, col: number) =>
    page.locator(`td[data-row-index="0"][data-col-index="${col}"]`);

async function run(page: Page) {
    await page.getByRole('button', {name: /^Run \(/}).click();
    await expect(cell(page, 1)).toBeVisible();
    await page.waitForTimeout(700);
}

/** Selects a spinner's text and types real keys, one by one. */
async function typeKeys(page: Page, index: number, keys: string) {
    const box = page.getByRole('spinbutton').nth(index);
    await box.click();
    await box.press('ControlOrMeta+a');
    await box.pressSequentially(keys, {delay: 250});
}

const submit = (page: Page) => page.getByRole('button', {name: 'Submit Changes', exact: true});

async function edit(
    page: Page,
    o: {
        step: string;
        col: number;
        expected: string;
        read: () => string;
        act: () => Promise<void>;
        inEditor?: boolean;
    },
) {
    const shot = (what: string) =>
        page.screenshot({path: path.join(out, `${o.step}-${what}.png`)});
    await run(page);
    const start = o.read();
    await shot('1-grid-before');
    if (o.inEditor !== false) {
        await cell(page, o.col).dblclick();
        await expect(page.getByRole('spinbutton').first()).toBeVisible();
        await shot('2-editor-open');
    }
    await o.act();
    if (o.inEditor !== false) {
        await shot('3-editor-edited');
        await cell(page, 0).click();
        await expect(page.getByRole('spinbutton')).toHaveCount(0);
    }
    await page.waitForTimeout(500);
    const editorValue = (await cell(page, o.col).innerText()).trim();
    const pending = await submit(page).isVisible();
    await shot('4-grid-pending');
    if (pending) {
        const saved = page.waitForResponse((r) => r.url().includes('/rpc/update_record'));
        await submit(page).click();
        const response = await saved;
        notes.push(`${o.step}: update_record ${response.request().postData()} -> ${response.status()} ${await response.text()}`);
        await expect(submit(page)).toHaveCount(0);
    }
    const database = o.read();
    await run(page);
    await shot('5-grid-after-rerun');
    steps.push({
        step: o.step,
        start,
        expected: o.expected,
        editorValue,
        pending,
        database,
        gridAfterRerun: (await cell(page, o.col).innerText()).trim(),
    });
}

const mysqlParams = {
    driver: 'mysql',
    host: '127.0.0.1',
    port: 43306,
    username: 'root',
    password: 'tabularis-e2e',
    database: 'tabularis_e2e',
};
const readAt = () => mysql('SELECT at FROM t WHERE id = 1');
const readLen = () => mysql('SELECT len FROM t WHERE id = 1');
function resetMysql(at: string) {
    mysql(
        `DROP TABLE IF EXISTS t; CREATE TABLE t (id INT PRIMARY KEY, at DATETIME(6), len TIME(6)); INSERT INTO t VALUES (1, '${at}', '10:30:15.123456')`,
    );
}

test.use({viewport: {width: 1280, height: 720}});
test.setTimeout(180_000);
test.afterAll(() => {
    const suffix = steps.length ? steps.map((s) => s.step).join('_').slice(0, 20) : 'none';
    fs.writeFileSync(path.join(out, `results-${suffix}.json`), JSON.stringify({variant, steps, notes}, null, 2));
    console.log(JSON.stringify({variant, steps}, null, 2));
});

test('mysql', async ({page}) => {
    resetMysql('2026-03-01 10:00:00.123456');
    await open(page, mysqlParams, 'MySQL dates');
    await edit(page, {
        step: 's3-hour',
        col: 1,
        expected: '2026-03-01 11:00:00.123456',
        read: readAt,
        act: () => typeKeys(page, 1, '11'),
    });
    // Same start on both variants, so step 4 shows only its own effect.
    resetMysql('2026-03-01 11:00:00.123456');
    await edit(page, {
        step: 's4-year',
        col: 1,
        expected: '2027-03-01 11:00:00.123456',
        read: readAt,
        act: () => typeKeys(page, 0, '2027'),
    });
    await edit(page, {
        step: 's5-minute',
        col: 2,
        expected: '10:31:15.123456',
        read: readLen,
        act: () => typeKeys(page, 1, '31'),
    });
    resetMysql('2026-03-01 11:00:00.123456');
    await edit(page, {
        step: 's7-no-change',
        col: 1,
        expected: '2026-03-01 11:00:00.123456',
        read: readAt,
        act: async () => undefined,
    });
    await edit(page, {
        step: 's8-now',
        col: 1,
        expected: 'server time, whole seconds',
        read: readAt,
        inEditor: false,
        act: async () => {
            await cell(page, 1).click({button: 'right'});
            await page.screenshot({path: path.join(out, 's8-now-2-menu.png')});
            await page.getByText('Insert Current Timestamp', {exact: true}).click();
            await expect(submit(page)).toBeVisible();
        },
    });
    notes.push(`s8 server NOW(6) just after: ${mysql('SELECT NOW(6)')}`);
    if (variant === 'branch') {
        for (const s of steps.slice(0, 4)) expect.soft(s.database, s.step).toBe(s.expected);
        expect.soft(steps[3].pending).toBe(false);
        expect.soft(steps[4].database).toMatch(/ \d\d:\d\d:\d\d\.000000$/);
    }
});

test('sqlite', async ({page}) => {
    const first = steps.length;
    fs.rmSync(sqliteFile, {force: true});
    sqlite("CREATE TABLE t (id INTEGER PRIMARY KEY, at DATETIME); INSERT INTO t VALUES (1, '2026-03-01T10:00:00Z');");
    await open(page, {driver: 'sqlite', database: sqliteFile}, 'SQLite dates');
    await edit(page, {
        step: 's9-sqlite-hour',
        col: 1,
        expected: '2026-03-01T11:00:00Z',
        read: () => sqlite('SELECT at FROM t WHERE id = 1'),
        act: () => typeKeys(page, 1, '11'),
    });
    if (variant === 'branch') expect.soft(steps[first].database).toBe(steps[first].expected);
});

test.describe('recording', () => {
    test.skip(variant !== 'branch');
    test('hour and year', async ({browser, baseURL}) => {
        resetMysql('2026-03-01 10:00:00.123456');
        const began = Date.now();
        const size = {width: 1280, height: 720};
        const context = await browser.newContext({
            baseURL,
            viewport: size,
            recordVideo: {dir: out, size},
            storageState: path.resolve(import.meta.dirname, '../.runtime/storage-state.json'),
        });
        const page = await context.newPage();
        await open(page, mysqlParams, 'MySQL recording');
        await run(page);
        fs.writeFileSync(path.join(out, 'video-offset'), String((Date.now() - began) / 1000));
        await page.waitForTimeout(1500);
        await cell(page, 1).dblclick();
        await page.waitForTimeout(1000);
        await typeKeys(page, 1, '11');
        await page.waitForTimeout(800);
        await typeKeys(page, 0, '2027');
        await page.waitForTimeout(1200);
        await cell(page, 0).click();
        await page.waitForTimeout(1500);
        await submit(page).click();
        await expect(submit(page)).toHaveCount(0);
        await page.waitForTimeout(800);
        await run(page);
        await page.waitForTimeout(1500);
        const video = page.video();
        await context.close();
        await video?.saveAs(path.join(out, 'edit.webm'));
        await video?.delete();
        expect(readAt()).toBe('2027-03-01 11:00:00.123456');
    });
});
