import {test} from '@playwright/test';
import {liteConn, lite, log, makeScript, openCompare, run, setup, side} from './tryout-lib';

test('sqlite target: green button then run all', async ({page}) => {
    test.setTimeout(400_000);
    const ctx = await setup(page, 'litebtn');
    const l = await liteConn(ctx, 'db');
    lite(l.file, `CREATE TABLE a(id INTEGER PRIMARY KEY, v TEXT); CREATE TABLE b(id INTEGER PRIMARY KEY, v TEXT);
        INSERT INTO a VALUES (1,'a'),(2,'b'); INSERT INTO b VALUES (1,'x');`);
    await openCompare(ctx);
    await side(ctx, 'Source', l.name, 'a');
    await side(ctx, 'Target', l.name, 'b');
    await run(ctx);
    await makeScript(ctx);
    await page.getByRole('dialog').getByRole('button', {name: 'Open in console'}).click();
    await page.waitForTimeout(3000);
    const state = (label: string) => {
        let write = 'ok';
        try { lite(l.file, "UPDATE b SET v=v WHERE id=1;"); } catch (e) { write = String((e as {stderr?: string}).stderr); }
        log('litebtn', label, {rows: lite(l.file, 'SELECT * FROM b ORDER BY id'), otherWriter: write});
    };
    const green = page.getByRole('button', {name: /^Run( Statement)? \(/});
    await green.click();
    await page.waitForTimeout(3000);
    await ctx.shot('after-green');
    state('after-green');
    await page.locator('.monaco-editor:visible').first().click({position: {x: 300, y: 12}});
    await page.keyboard.press('ControlOrMeta+Shift+Enter');
    await page.waitForTimeout(8000);
    await ctx.shot('after-run-all');
    state('after-run-all');
});
