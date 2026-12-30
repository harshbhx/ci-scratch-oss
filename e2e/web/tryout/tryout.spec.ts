import {test, type Page} from '@playwright/test';
import fs from 'node:fs';
import {apply, banners, choose, filter, liteConn, lite, log, makeScript, my, NAMES, openCompare, pg, run, setup, side, OUT, type Ctx, type Engine} from './tryout-lib';

test.beforeEach(() => test.setTimeout(600_000));
test.use({actionTimeout: 20_000});

const exec = (e: Engine, file: string, sql: string) => (e === 'my' ? my(sql) : e === 'pg' ? pg(sql) : lite(file, sql));

const COLS: Record<Engine, string> = {
    my: 'id int primary key, name varchar(50), price decimal(12,2), ratio double, active boolean, born date, created datetime, note text, meta json, big bigint',
    pg: 'id int primary key, name varchar(50), price numeric(12,2), ratio double precision, active boolean, born date, created timestamp, note text, meta jsonb, big bigint',
    lite: 'id INTEGER PRIMARY KEY, name VARCHAR(50), price DECIMAL(12,2), ratio REAL, active BOOLEAN, born DATE, created DATETIME, note TEXT, meta JSON, big BIGINT',
};
function rows(e: Engine): string {
    const T = e === 'pg' ? 'true' : '1';
    const F = e === 'pg' ? 'false' : '0';
    const long = 'line one\nline "two"\n' + 'x'.repeat(600) + "\nit''s the end";
    return [
        `(1,'alice',10.50,0.1,${T},'2001-02-03','2024-05-06 07:08:09','plain','{"a": 1, "b": [1, 2]}',1)`,
        `(2,'Zoë 🚀 中文',0.00,1.5,${F},'1970-01-01','2024-01-01 00:00:00',NULL,'{"k": "vé"}',2)`,
        `(3,'',99999.99,-2.25,${T},'2024-02-29','2024-02-29 23:59:59','','[]',3)`,
        `(4,'dora',1.00,3.14159265358979,${F},'1999-12-31','1999-12-31 23:59:59','${long}','{}',4)`,
        `(5,'eve',-5.25,1e10,${T},'2030-01-01','2030-01-01 12:00:00','back\\${e === 'my' ? '\\' : ''}slash','{"z": null}',9223372036854775000)`,
        `(6,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL)`,
    ].join(',');
}
const seed = (e: Engine, file: string, table: string) =>
    exec(e, file, `DROP TABLE IF EXISTS ${table}; CREATE TABLE ${table} (${COLS[e]}); INSERT INTO ${table} VALUES ${rows(e)};`);
const mutate = (e: Engine, file: string, table: string) =>
    exec(e, file, `DELETE FROM ${table} WHERE id=2; UPDATE ${table} SET name='carol', price=1.23, note=NULL WHERE id=3;
      UPDATE ${table} SET created='2000-01-01 00:00:00', meta='{"z": 2}', active=${e === 'pg' ? 'false' : '0'} WHERE id=5;
      INSERT INTO ${table}(id,name) VALUES (99,'only in target');`);
const dump = (e: Engine, file: string, table: string) => exec(e, file, `SELECT * FROM ${table} ORDER BY id;`);

async function conn(ctx: Ctx, e: Engine, label: string) {
    if (e !== 'lite') return {file: '', name: NAMES[e]};
    return liteConn(ctx, label);
}

const PAIRS: [Engine, Engine][] = [['my', 'my'], ['pg', 'pg'], ['lite', 'lite'], ['my', 'pg'], ['pg', 'my'], ['my', 'lite'], ['lite', 'my'], ['pg', 'lite'], ['lite', 'pg']];

for (const [a, b] of PAIRS) {
    test(`pair ${a}->${b}`, async ({page}) => {
        const ctx = await setup(page, `${a}2${b}`);
        const src = await conn(ctx, a, 'src');
        const dst = await conn(ctx, b, 'dst');
        const s = `s_${a}_${b}`;
        const t = `t_${a}_${b}`;
        seed(a, src.file, s);
        seed(b, dst.file, t);
        await openCompare(ctx);
        await side(ctx, 'Source', src.name, s);
        await side(ctx, 'Target', dst.name, t);
        await ctx.shot('setup');
        await run(ctx);
        await ctx.shot('same-data');
        mutate(b, dst.file, t);
        await run(ctx);
        await ctx.shot('mutated');
        const sql = await makeScript(ctx);
        log(ctx.name, 'sql', sql);
        if (sql === null) return;
        await ctx.shot('script');
        await apply(ctx);
        log(ctx.name, 'target-after', dump(b, dst.file, t).slice(0, 2500));
        await openCompare(ctx);
        await ctx.shot('reopened');
        await run(ctx);
        await ctx.shot('after-apply');
    });
}

test('large table mysql->pg', async ({page}) => {
    const ctx = await setup(page, 'large');
    my(`DROP TABLE IF EXISTS big_s; CREATE TABLE big_s(id int primary key, name varchar(40), amount decimal(10,2), created datetime, note varchar(100));
        SET SESSION cte_max_recursion_depth=300000;
        INSERT INTO big_s WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<200000)
        SELECT i, CONCAT('user',i), i%1000+0.5, '2024-01-01' + INTERVAL i MINUTE, CONCAT('note ',i) FROM n;`);
    pg(`DROP TABLE IF EXISTS big_t; CREATE TABLE big_t(id int primary key, name varchar(40), amount numeric(10,2), created timestamp, note varchar(100));
        INSERT INTO big_t SELECT i, 'user'||i, i%1000+0.5, timestamp '2024-01-01' + i*interval '1 minute', 'note '||i FROM generate_series(1,200000) i;
        DELETE FROM big_t WHERE id % 400 = 0; UPDATE big_t SET amount=amount+1 WHERE id % 201 = 0;
        INSERT INTO big_t SELECT i,'extra'||i,1,now(),'x' FROM generate_series(200001,200300) i;`);
    await openCompare(ctx);
    await side(ctx, 'Source', NAMES.my, 'big_s');
    await side(ctx, 'Target', NAMES.pg, 'big_t');
    const button = page.getByRole('button', {name: /^Compare( again)?$/});
    await page.waitForTimeout(1500);
    await button.click();
    await page.waitForTimeout(700);
    await ctx.shot('progress');
    const stop = page.getByRole('button', {name: 'Stop'});
    if (await stop.isVisible()) {
        await stop.click();
        await page.waitForTimeout(2000);
        await ctx.shot('stopped');
    } else log('large', 'no-stop-button');
    await run(ctx);
    await ctx.shot('result');
    await page.keyboard.press('F7');
    await page.keyboard.press('F7');
    await page.keyboard.press('F7');
    await ctx.shot('f7');
    const grid = page.getByRole('grid');
    await grid.focus();
    await page.keyboard.press('End');
    await page.waitForTimeout(1500);
    await ctx.shot('end');
    await page.keyboard.press('Enter');
    await page.waitForTimeout(500);
    await ctx.shot('detail');
    await page.keyboard.press('Escape');
    await page.getByRole('button', {name: /Only in source/}).click();
    await page.waitForTimeout(1200);
    await ctx.shot('kind-off');
    const sql = await makeScript(ctx);
    log('large', 'sql-head', sql?.slice(0, 600));
    await ctx.shot('script');
    if (sql === null) return;
    const started = Date.now();
    await apply(ctx, 1000);
    log('large', 'apply-started-ms', Date.now() - started);
    await page.getByRole('button', {name: 'Stop', exact: true}).waitFor({state: 'hidden', timeout: 420_000}).catch(() => log('large', 'still-running'));
    await page.waitForTimeout(3000);
    await ctx.shot('after-long-run');
    log('large', 'run-ms', Date.now() - started);
    const commit = page.getByRole('button', {name: 'Commit', exact: true});
    if (await commit.isVisible().catch(() => false)) await commit.click();
    await page.waitForTimeout(4000);
    await ctx.shot('after-commit');
    await openCompare(ctx);
    await run(ctx);
    await ctx.shot('recompare');
});

test('keys, filters, columns', async ({page}) => {
    const ctx = await setup(page, 'keys');
    my(`DROP TABLE IF EXISTS nopk_s, nopk_t; CREATE TABLE nopk_s(region varchar(10), code int, label varchar(30), updated_at datetime, only_src int);
        CREATE TABLE nopk_t(Region varchar(10), Code int, Label varchar(30), updated_at datetime, only_tgt int);
        INSERT INTO nopk_s VALUES ('eu',1,'one','2024-01-01',1),('eu',2,'two','2024-01-01',1),('us',1,'uno','2024-01-01',1),('us',2,'dup','2024-01-01',1),('us',2,'dup2','2024-01-01',1),(NULL,3,'nullkey','2024-01-01',1),('ap',9,'new','2024-01-01',1);
        INSERT INTO nopk_t VALUES ('eu',1,'ONE ','2025-09-09',2),('eu',2,'two changed','2025-09-09',2),('us',1,'uno','2025-09-09',2),('us',2,'dup','2025-09-09',2),(NULL,3,'nullkey','2025-09-09',2),('zz',1,'gone','2025-09-09',2);`);
    await openCompare(ctx);
    await side(ctx, 'Source', NAMES.my, 'nopk_s');
    await side(ctx, 'Target', NAMES.my, 'nopk_t');
    await page.waitForTimeout(1500);
    await ctx.shot('no-pk');
    await page.getByRole('button', {name: /Key: |Columns/}).click();
    await page.waitForTimeout(500);
    await ctx.shot('columns');
    await page.getByRole('checkbox', {name: 'Use region as key'}).check();
    await page.waitForTimeout(800);
    await run(ctx);
    await ctx.shot('single-dup-key');
    await page.getByRole('checkbox', {name: 'Use code as key'}).check();
    await page.getByRole('checkbox', {name: 'Compare updated_at'}).uncheck();
    await page.getByRole('checkbox', {name: 'Ignore case'}).check();
    await page.getByRole('checkbox', {name: 'Ignore spaces around text'}).check();
    await page.waitForTimeout(800);
    await ctx.shot('stale');
    await run(ctx);
    await ctx.shot('composite');
    log('keys', 'sql', await makeScript(ctx));
    await ctx.shot('script');
    await page.keyboard.press('Escape');
    await page.getByRole('dialog').getByRole('button', {name: /close/i}).click({timeout: 3000}).catch(() => {});

    await filter(ctx, 'Source', "region = 'eu'");
    await run(ctx);
    await ctx.shot('filter-source-only');
    log('keys', 'sql-filter1', await makeScript(ctx));
    await page.getByRole('dialog').getByRole('button', {name: /close/i}).click();
    await filter(ctx, 'Target', "Region = 'eu'");
    await run(ctx);
    await ctx.shot('filter-both');
    await filter(ctx, 'Target', "nosuchcol = 1");
    await ctx.shot('filter-bad-planned');
    await run(ctx);
    await ctx.shot('filter-bad');
    await filter(ctx, 'Target', 'WHERE code = 1');
    await run(ctx);
    await ctx.shot('filter-with-where-word');
    await filter(ctx, 'Target', 'code = 1;');
    await run(ctx);
    await ctx.shot('filter-semicolon');
    await filter(ctx, 'Target', '');
    await filter(ctx, 'Source', '');
    await page.getByRole('button', {name: 'Swap source and target'}).click();
    await page.waitForTimeout(1500);
    await ctx.shot('swapped');
    await run(ctx);
    await ctx.shot('swapped-result');
    await page.reload();
    await page.waitForTimeout(4000);
    await ctx.shot('after-reload');
    log('keys', 'after-reload', await banners(ctx));
});

test('pg types: identity, serial, enum, uuid, arrays, tz', async ({page}) => {
    const ctx = await setup(page, 'pgtypes');
    pg(`DROP SCHEMA IF EXISTS shop CASCADE; CREATE SCHEMA shop;
        CREATE TABLE shop.ident_s(id int GENERATED ALWAYS AS IDENTITY PRIMARY KEY, v text);
        CREATE TABLE shop.ident_t(id int GENERATED ALWAYS AS IDENTITY PRIMARY KEY, v text);
        INSERT INTO shop.ident_s(v) VALUES ('a'),('b'),('c'); INSERT INTO shop.ident_t(v) VALUES ('a');
        DROP TYPE IF EXISTS mood CASCADE; CREATE TYPE mood AS ENUM ('sad','happy');
        CREATE TABLE shop."Order Items"("Id" serial PRIMARY KEY, "user" uuid, tags text[], m mood, at timestamptz, "Group Name" text, dur interval, bin bytea, f real);
        CREATE TABLE public.order_copy(LIKE shop."Order Items" INCLUDING ALL);
        INSERT INTO shop."Order Items" VALUES (1,'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11','{a,"b c",NULL}','happy','2024-03-10 01:30:00+02','g1','1 day 02:00', '\\x00ff10', 0.1),(2,NULL,'{}','sad','2024-10-27 02:30:00+00','g2','-3 mons','\\x', 3.3);`);
    await openCompare(ctx);
    await side(ctx, 'Source', NAMES.pg, 'ident_s', 'shop');
    await side(ctx, 'Target', NAMES.pg, 'ident_t', 'shop');
    await run(ctx);
    await ctx.shot('identity');
    log('pgtypes', 'identity-sql', await makeScript(ctx));
    await ctx.shot('identity-script');
    await apply(ctx);
    log('pgtypes', 'identity-after', pg('SELECT * FROM shop.ident_t ORDER BY id'));
    await openCompare(ctx);
    await side(ctx, 'Source', NAMES.pg, 'Order Items', 'shop');
    await side(ctx, 'Target', NAMES.pg, 'order_copy', 'public');
    await run(ctx);
    await ctx.shot('types');
    log('pgtypes', 'types-sql', await makeScript(ctx));
    await ctx.shot('types-script');
    await apply(ctx);
    log('pgtypes', 'types-after', pg('SELECT * FROM public.order_copy ORDER BY 1'));
    await openCompare(ctx);
    await run(ctx);
    await ctx.shot('types-recompare');
});

test('dev to fresh: app schemas from different engines', async ({page}) => {
    const ctx = await setup(page, 'migrate');
    const l = await liteConn(ctx, 'app');
    lite(l.file, `DROP TABLE IF EXISTS users; CREATE TABLE users(id INTEGER PRIMARY KEY AUTOINCREMENT, email TEXT UNIQUE NOT NULL, is_admin INTEGER NOT NULL DEFAULT 0, created_at TEXT, settings TEXT, uid TEXT);
        INSERT INTO users(email,is_admin,created_at,settings,uid) VALUES ('a@x.io',1,'2024-01-02T03:04:05Z','{"t":1}','a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11'),('b@x.io',0,'2024-01-02 03:04:05',NULL,'A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A12');`);
    pg(`DROP TABLE IF EXISTS users; CREATE TABLE users(id serial PRIMARY KEY, email text UNIQUE NOT NULL, is_admin boolean NOT NULL DEFAULT false, created_at timestamptz, settings jsonb, uid uuid);`);
    my(`DROP TABLE IF EXISTS users; CREATE TABLE users(id int AUTO_INCREMENT PRIMARY KEY, email varchar(100) UNIQUE NOT NULL, is_admin tinyint(1) NOT NULL DEFAULT 0, created_at timestamp NULL, settings json, uid char(36));`);
    await openCompare(ctx);
    await side(ctx, 'Source', l.name, 'users');
    await side(ctx, 'Target', NAMES.pg, 'users');
    await run(ctx);
    await ctx.shot('to-pg');
    log('migrate', 'sql-pg', await makeScript(ctx));
    await ctx.shot('to-pg-script');
    await apply(ctx);
    log('migrate', 'pg-after', pg('SELECT * FROM users ORDER BY id'));
    let next = '';
    try { next = pg("INSERT INTO users(email) VALUES ('new@x.io') RETURNING id"); } catch (e) { next = String((e as {stderr?: string}).stderr ?? e); }
    log('migrate', 'pg-next-insert', next);
    await openCompare(ctx);
    await run(ctx);
    await ctx.shot('to-pg-again');
    await choose(ctx, 'Target', 'Connection', NAMES.my);
    await choose(ctx, 'Target', 'Table', 'users');
    await run(ctx);
    await ctx.shot('to-mysql');
    log('migrate', 'sql-my', await makeScript(ctx));
    await apply(ctx);
    log('migrate', 'my-after', my('SELECT * FROM users ORDER BY id'));
    await openCompare(ctx);
    await run(ctx);
    await ctx.shot('to-mysql-again');
});

test('entry points and small things', async ({page}) => {
    const ctx = await setup(page, 'entry');
    pg(`DROP TABLE IF EXISTS e1, e2; CREATE TABLE e1(id int primary key, v text); CREATE TABLE e2(id int primary key, v text); INSERT INTO e1 VALUES (1,'a'); INSERT INTO e2 VALUES (1,'a');`);
    const all = await (await import('./rpc')).rpc<{id: string; name: string}[]>(page, 'get_connections');
    const id = all.find((c) => c.name === NAMES.pg)!.id;
    await page.goto(`/connections/${id}/editor`);
    await page.waitForTimeout(3000);
    await ctx.shot('pg-explorer');
    await page.getByText('e1', {exact: true}).first().click({button: 'right', timeout: 8000}).catch((e) => log('entry', 'no-e1', String(e).slice(0, 200)));
    await ctx.shot('menu');
    await page.getByText('Compare data…', {exact: true}).click({timeout: 5000}).catch(() => log('entry', 'no-menu-item'));
    await page.waitForTimeout(2500);
    await ctx.shot('opened');
    await page.getByRole('button', {name: 'Target: Connection'}).click().catch(() => {});
    await ctx.shot('target-connections');
    await page.keyboard.press('Escape');
    await choose(ctx, 'Target', 'Table', 'e1').catch(() => log('entry', 'no-same-table'));
    await page.waitForTimeout(1500);
    await ctx.shot('same-table');
    await choose(ctx, 'Target', 'Table', 'e2');
    await run(ctx);
    await ctx.shot('no-diff');
    await page.setViewportSize({width: 1024, height: 700});
    await page.waitForTimeout(500);
    await ctx.shot('small-window');
    await page.keyboard.press('ControlOrMeta+Shift+P');
    await page.waitForTimeout(800);
    await ctx.shot('palette');
});
