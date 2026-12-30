import {test, type Page} from '@playwright/test';
import {apply, liteConn, lite, log, makeScript, my, NAMES, openCompare, run, setup, side, type Ctx} from './tryout-lib';
import {rpc} from './rpc';

test.beforeEach(() => test.setTimeout(400_000));
test.use({actionTimeout: 20_000});

const SQL = `BEGIN;\nUPDATE "b" SET "v" = 'a' WHERE "id" = 1;\nINSERT INTO "b" ("id", "v") VALUES\n(2, 'b');\nCOMMIT;\n`;
function probe(file: string, label: string, when: string) {
    let write = 'ok';
    try { lite(file, ".timeout 5000\nUPDATE b SET v=v WHERE id=1;"); } catch (e) { write = String((e as {stderr?: string}).stderr).trim(); }
    log(label, when, {rows: lite(file, 'SELECT * FROM b ORDER BY id'), outsideWrite: write});
}
const green = (page: Page) => page.getByRole('button', {name: /^Run( Statement)? \(/});
const editor = (page: Page) => page.locator('.monaco-editor:visible').first();
async function runAll(page: Page) {
    await editor(page).click({position: {x: 300, y: 12}});
    await page.keyboard.press('ControlOrMeta+Shift+Enter');
    await page.waitForTimeout(6000);
}
async function prepare(ctx: Ctx) {
    const l = await liteConn(ctx, 'db');
    lite(l.file, `CREATE TABLE a(id INTEGER PRIMARY KEY, v TEXT); CREATE TABLE b(id INTEGER PRIMARY KEY, v TEXT);
        INSERT INTO a VALUES (1,'a'),(2,'b'); INSERT INTO b VALUES (1,'x');`);
    return l;
}
async function fromCompare(ctx: Ctx, l: {name: string}) {
    await openCompare(ctx);
    await side(ctx, 'Source', l.name, 'a');
    await side(ctx, 'Target', l.name, 'b');
    await run(ctx);
    await makeScript(ctx);
    await ctx.page.getByRole('dialog').getByRole('button', {name: 'Open in console'}).click();
    await ctx.page.waitForTimeout(3000);
}
async function plainConsole(ctx: Ctx, l: {name: string}) {
    const all = await rpc<{id: string; name: string}[]>(ctx.page, 'get_connections');
    await ctx.page.goto(`/connections/${all.find((c) => c.name === l.name)!.id}/editor`);
    await ctx.page.waitForTimeout(3000);
    await editor(ctx.page).click({position: {x: 300, y: 12}});
    await ctx.page.keyboard.press('ControlOrMeta+A');
    await ctx.page.evaluate(() => undefined);
    await ctx.page.keyboard.insertText(SQL);
    await ctx.page.keyboard.press('ControlOrMeta+Home');
    await ctx.page.waitForTimeout(1500);
}

for (const c of ['A-runall-only', 'B-green-then-runall', 'C-plain-console', 'D-green-twice-none']) {
    test(`lock ${c}`, async ({page}) => {
        const k = c[0];
        const ctx = await setup(page, `lock${k}`);
        const l = await prepare(ctx);
        if (k === 'C') await plainConsole(ctx, l); else await fromCompare(ctx, l);
        probe(l.file, c, 'opened');
        if (k !== 'A') {
            await green(page).click();
            await page.waitForTimeout(3000);
            probe(l.file, c, 'after-green');
        }
        if (k !== 'D') await runAll(page);
        await ctx.shot('done');
        probe(l.file, c, 'now');
        await page.waitForTimeout(35_000);
        probe(l.file, c, 'after-35s');
        if (k === 'B' || k === 'C') {
            await runAll(page);
            await ctx.shot('runall-again');
            probe(l.file, c, 'after-second-runall');
            const tab = page.getByRole('button', {name: /close/i}).last();
            await page.keyboard.press('ControlOrMeta+W');
            await page.waitForTimeout(3000);
            await ctx.shot('after-close');
            probe(l.file, c, 'after-close-tab');
            void tab;
        }
    });
}

test('custom composite key with an excluded column, applied', async ({page}) => {
    const ctx = await setup(page, 'ckey');
    my(`DROP TABLE IF EXISTS ck_s, ck_t; CREATE TABLE ck_s(region varchar(10), code int, label varchar(30), updated_at datetime); CREATE TABLE ck_t LIKE ck_s;
        INSERT INTO ck_s VALUES ('eu',1,'one','2024-01-01'),('eu',2,'two','2024-01-01'),('us',2,'dup','2024-01-01'),('us',2,'dup2','2024-01-01'),(NULL,3,'nullkey-src','2024-01-01'),('ap',9,'new','2024-01-01');
        INSERT INTO ck_t VALUES ('eu',1,'one','2025-09-09'),('eu',2,'old','2025-09-09'),('us',2,'dup-target','2025-09-09'),(NULL,3,'nullkey-tgt','2025-09-09'),('zz',1,'gone','2025-09-09');`);
    await openCompare(ctx);
    await side(ctx, 'Source', NAMES.my, 'ck_s');
    await side(ctx, 'Target', NAMES.my, 'ck_t');
    await page.getByRole('button', {name: /Key: |Columns/}).click();
    await page.getByRole('checkbox', {name: 'Use region as key'}).check();
    await page.getByRole('checkbox', {name: 'Use code as key'}).check();
    await page.getByRole('checkbox', {name: 'Compare updated_at'}).uncheck();
    await run(ctx);
    log('ckey', 'sql', await makeScript(ctx));
    await apply(ctx);
    log('ckey', 'after', my('SELECT * FROM ck_t ORDER BY region, code, label'));
});
