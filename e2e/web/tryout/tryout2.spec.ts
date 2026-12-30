import {test} from '@playwright/test';
import {apply, choose, liteConn, lite, log, makeScript, my, NAMES, openCompare, pg, run, setup, side} from './tryout-lib';
import {rpc} from './rpc';

test.beforeEach(() => test.setTimeout(600_000));
test.use({actionTimeout: 20_000});

const BIG = (n: number) => `SET SESSION cte_max_recursion_depth=300000;
  INSERT INTO __T__ WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<${n}) SELECT i, CONCAT('user',i), CONCAT('note number ',i) FROM n;`;

test('green run button on a generated script', async ({page}) => {
    const ctx = await setup(page, 'runbtn');
    my(`DROP TABLE IF EXISTS rb_s, rb_t; CREATE TABLE rb_s(id int primary key, v varchar(20)); CREATE TABLE rb_t LIKE rb_s;
        INSERT INTO rb_s VALUES (1,'a'),(2,'b'),(3,'c'),(4,'d'); INSERT INTO rb_t VALUES (1,'x'),(2,'y'),(3,'z');`);
    await openCompare(ctx);
    await side(ctx, 'Source', NAMES.my, 'rb_s');
    await side(ctx, 'Target', NAMES.my, 'rb_t');
    await run(ctx);
    log('runbtn', 'sql', await makeScript(ctx));
    await page.getByRole('dialog').getByRole('button', {name: 'Open in console'}).click();
    await page.waitForTimeout(3000);
    await ctx.shot('console-opened');
    await page.getByRole('button', {name: /^Run( Statement)? \(/}).click();
    await page.waitForTimeout(3000);
    await ctx.shot('after-green-button');
    log('runbtn', 'before-commit', my('SELECT * FROM rb_t ORDER BY id'));
    await page.getByRole('button', {name: 'Commit', exact: true}).click();
    await page.waitForTimeout(3000);
    await ctx.shot('after-commit');
    log('runbtn', 'after-commit', my('SELECT * FROM rb_t ORDER BY id'));
    // back to the compare tab through the connection rail, as a user would
    await page.getByRole('button', {name: new RegExp(ctx.hubName)}).first().click({timeout: 5000}).catch(async () => {
        await page.getByTitle(new RegExp(ctx.hubName)).first().click({timeout: 5000}).catch(() => log('runbtn', 'no-rail-button'));
    });
    await page.waitForTimeout(2000);
    await ctx.shot('back-on-compare');
});

test('serial note with a longer script', async ({page}) => {
    const ctx = await setup(page, 'serial');
    my(`DROP TABLE IF EXISTS ser_s; CREATE TABLE ser_s(id int primary key, name varchar(40), note varchar(100)); ${BIG(3000).replace('__T__', 'ser_s')}`);
    pg(`DROP TABLE IF EXISTS ser_t; CREATE TABLE ser_t(id serial primary key, name varchar(40), note varchar(100));`);
    await openCompare(ctx);
    await side(ctx, 'Source', NAMES.my, 'ser_s');
    await side(ctx, 'Target', NAMES.pg, 'ser_t');
    await run(ctx);
    const sql = await makeScript(ctx);
    log('serial', 'preview-has-note', {has: sql?.includes('setval'), length: sql?.length});
    await ctx.shot('script');
    const download = page.waitForEvent('download');
    await page.getByRole('dialog').getByRole('button', {name: 'Save…'}).click();
    const fs = await import('node:fs');
    const file = await (await download).path();
    const full = fs.readFileSync(file, 'utf8');
    log('serial', 'saved', {bytes: full.length, tail: full.slice(-400)});
    await apply(ctx, 15000);
    log('serial', 'count', pg('SELECT count(*) FROM ser_t'));
    try { pg("INSERT INTO ser_t(name) VALUES ('next')"); log('serial', 'next-insert', 'ok'); } catch (e) { log('serial', 'next-insert', String((e as {stderr?: string}).stderr)); }
});

test('large apply mysql->pg', async ({page}) => {
    const ctx = await setup(page, 'large2');
    my(`DROP TABLE IF EXISTS big_s; CREATE TABLE big_s(id int primary key, name varchar(40), note varchar(100)); ${BIG(100000).replace('__T__', 'big_s')}`);
    pg(`DROP TABLE IF EXISTS big_t; CREATE TABLE big_t(id int primary key, name varchar(40), note varchar(100));
        INSERT INTO big_t SELECT i, 'user'||i, 'note number '||i FROM generate_series(1,100000) i;
        DELETE FROM big_t WHERE id % 100 = 0; UPDATE big_t SET note='changed' WHERE id % 101 = 0;
        INSERT INTO big_t SELECT i,'extra'||i,'x' FROM generate_series(100001,100300) i;`);
    await openCompare(ctx);
    await side(ctx, 'Source', NAMES.my, 'big_s');
    await side(ctx, 'Target', NAMES.pg, 'big_t');
    await run(ctx);
    await makeScript(ctx);
    const started = Date.now();
    await apply(ctx, 30000);
    log('large2', 'rows-after', pg("SELECT count(*), count(*) FILTER (WHERE note='changed'), count(*) FILTER (WHERE id>100000) FROM big_t"));
    log('large2', 'ms', Date.now() - started);
    await openCompare(ctx);
    await run(ctx);
    await ctx.shot('recompare');
});

test('from a PostgreSQL table, same table, no difference, small window', async ({page}) => {
    const ctx = await setup(page, 'entry2');
    pg(`DROP TABLE IF EXISTS e1, e2; CREATE TABLE e1(id int primary key, v text); CREATE TABLE e2(id int primary key, v text); INSERT INTO e1 VALUES (1,'a'); INSERT INTO e2 VALUES (1,'a');`);
    const all = await rpc<{id: string; name: string}[]>(page, 'get_connections');
    const id = all.find((c) => c.name === NAMES.pg)!.id;
    await page.goto(`/connections/${id}/editor`);
    await page.waitForTimeout(3000);
    await page.getByText('public', {exact: true}).first().click();
    await page.getByRole('button', {name: 'Confirm'}).click();
    await page.waitForTimeout(2000);
    await ctx.shot('explorer');
    await page.getByText('e1', {exact: true}).first().click({button: 'right'});
    await ctx.shot('menu');
    await page.getByText('Compare data…', {exact: true}).click();
    await page.waitForTimeout(3000);
    await ctx.shot('opened');
    await choose(ctx, 'Target', 'Table', 'e1').catch(() => log('entry2', 'no-same-table-option'));
    await page.waitForTimeout(1500);
    await ctx.shot('same-table');
    await choose(ctx, 'Target', 'Table', 'e2');
    await run(ctx);
    await ctx.shot('no-diff');
    await page.setViewportSize({width: 1024, height: 700});
    await page.waitForTimeout(500);
    await ctx.shot('small-window');
});
