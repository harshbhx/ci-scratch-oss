import {expect, type Page} from '@playwright/test';
import {execFileSync} from 'node:child_process';
import fs from 'node:fs';
import {rpc} from './rpc';

export const OUT = '/tmp/tryout';
const PASS = 'tabularis-e2e';

export function my(sql: string): string {
    return execFileSync('mysql', ['-h127.0.0.1', '-P43306', '-uroot', `-p${PASS}`, '--default-character-set=utf8mb4', '-N', '-B', 'tabularis_e2e'], {input: sql, encoding: 'utf8', maxBuffer: 1 << 28});
}
export function pg(sql: string): string {
    return execFileSync('psql', [`postgresql://postgres:${PASS}@127.0.0.1:45432/tabularis_e2e`, '-v', 'ON_ERROR_STOP=1', '-qAt'], {input: sql, encoding: 'utf8', maxBuffer: 1 << 28});
}
export function lite(file: string, sql: string): string {
    return execFileSync('sqlite3', ['-bail', file], {input: sql, encoding: 'utf8', maxBuffer: 1 << 28});
}
export type Engine = 'my' | 'pg' | 'lite';

export function log(scenario: string, what: string, data: unknown = '') {
    const line = JSON.stringify({scenario, what, data});
    fs.appendFileSync(`${OUT}/log.jsonl`, line + '\n');
    console.log(line.slice(0, 1500));
}

export interface Ctx {
    page: Page;
    name: string;
    hubId: string;
    hubName: string;
    shot: (label: string) => Promise<void>;
}

export const NAMES: Record<Engine, string> = {my: 'mysql-db', pg: 'pg-db', lite: ''};

async function ensure(page: Page, name: string, params: Record<string, unknown>): Promise<string> {
    const all = await rpc<{id: string; name: string}[]>(page, 'get_connections');
    const found = all.find((c) => c.name === name);
    if (found) return found.id;
    const made = await rpc<{id: string}>(page, 'save_connection', {name, params: {...params, save_in_keychain: false}, environment: 'development'});
    return made.id;
}

/** A connection pair plus a throwaway SQLite "hub" to open the compare tab from. */
export async function setup(page: Page, name: string): Promise<Ctx> {
    await page.setViewportSize({width: 1440, height: 900});
    page.on('response', async (res) => {
        const m = res.url().match(/\/rpc\/(plan_data_compare|run_data_compare|build_data_compare_script|execute_query|execute_query_batch|execute_statements)/);
        if (!m) return;
        const body = await res.text().catch(() => '');
        if (m[1] === 'plan_data_compare' && !/"(issues|warnings)":\[\{/.test(body)) return;
        if (m[1].startsWith('execute') && !body.includes('"ok":false') && !body.includes('"error"')) return;
        log(name, m[1], body.slice(0, 5000));
    });
    page.on('pageerror', (e) => log(name, 'pageerror', String(e)));
    page.on('console', (m) => { if (m.type() === 'error') log(name, 'console', m.text().slice(0, 500)); });
    await page.goto('/connections');
    await ensure(page, NAMES.my, {driver: 'mysql', host: '127.0.0.1', port: 43306, username: 'root', password: PASS, database: 'tabularis_e2e'});
    await ensure(page, NAMES.pg, {driver: 'postgresql', host: '127.0.0.1', port: 45432, username: 'postgres', password: PASS, database: 'tabularis_e2e', ssl_mode: 'disable'});
    const hubFile = `${OUT}/hub_${name}.sqlite`;
    lite(hubFile, 'CREATE TABLE IF NOT EXISTS hub_start(id INTEGER PRIMARY KEY);');
    const hubName = `hub-${name}`;
    const hubId = await ensure(page, hubName, {driver: 'sqlite', database: hubFile});
    let n = 0;
    return {page, name, hubId, hubName, shot: async (label) => {
        await page.screenshot({path: `${OUT}/shots/${name}-${String(++n).padStart(2, '0')}-${label}.png`});
    }};
}

export async function liteConn(ctx: Ctx, label: string): Promise<{file: string; name: string}> {
    const file = `${OUT}/${ctx.name}_${label}.sqlite`;
    lite(file, 'SELECT 1;');
    const name = `lite-${ctx.name}-${label}`;
    await ensure(ctx.page, name, {driver: 'sqlite', database: file});
    return {file, name};
}

export async function openCompare(ctx: Ctx) {
    const {page} = ctx;
    await page.goto(`/connections/${ctx.hubId}/editor`);
    const view = page.getByRole('button', {name: 'Source: Connection'});
    await page.getByText('hub_start', {exact: true}).first().waitFor();
    if (await view.isVisible().catch(() => false)) return;
    await page.getByText('hub_start', {exact: true}).first().click({button: 'right'});
    await page.getByText('Compare data…', {exact: true}).click();
    await view.waitFor();
}

export async function choose(ctx: Ctx, side: 'Source' | 'Target', field: string, option: string) {
    const {page} = ctx;
    const trigger = page.getByRole('button', {name: `${side}: ${field}`});
    await expect(trigger).toBeEnabled();
    await trigger.click();
    await page.getByRole('option', {name: option, exact: true}).click();
}

export async function side(ctx: Ctx, which: 'Source' | 'Target', connection: string, table: string, schema = 'public') {
    await choose(ctx, which, 'Connection', connection);
    if (connection === NAMES.pg) {
        await ctx.page.waitForTimeout(800);
        const s = ctx.page.getByRole('button', {name: `${which}: Schema`});
        if (await s.isVisible() && !(await s.innerText()).includes(schema)) await choose(ctx, which, 'Schema', schema);
    }
    await choose(ctx, which, 'Table', table);
}

export async function filter(ctx: Ctx, which: 'Source' | 'Target', text: string) {
    const box = ctx.page.getByRole('textbox', {name: `${which}: Filter`});
    await box.fill(text);
    await box.press('Enter');
    await ctx.page.waitForTimeout(800);
}

export async function banners(ctx: Ctx): Promise<string[]> {
    const texts = await ctx.page.locator('p:visible').allInnerTexts();
    return texts.filter((t) => /left out|cannot|not |warn|No differences|key|fail|error|changed/i.test(t)).slice(0, 25);
}

export async function run(ctx: Ctx): Promise<any> {
    const {page} = ctx;
    const button = page.getByRole('button', {name: /^Compare( again)?$/});
    await page.waitForTimeout(1200);
    if (!(await button.isEnabled())) {
        log(ctx.name, 'compare-disabled', await banners(ctx));
        return null;
    }
    const answered = page.waitForResponse((r) => r.url().includes('/rpc/run_data_compare'), {timeout: 240_000});
    await button.click();
    const body = await (await answered).json();
    await page.waitForTimeout(1200);
    if (!body.ok) { log(ctx.name, 'run-failed', body.error); return null; }
    log(ctx.name, 'counts', {counts: body.data.counts, script: body.data.script, warnings: body.data.warnings, ms: body.data.durationMs});
    log(ctx.name, 'banners', await banners(ctx));
    return body.data;
}

/** Makes the script (all kinds ticked) and returns the dialog's preview. */
export async function makeScript(ctx: Ctx, deletes = true): Promise<string | null> {
    const {page} = ctx;
    const create = page.getByRole('button', {name: 'Create script…'});
    if (!(await create.isVisible().catch(() => false))) { log(ctx.name, 'no-script-button'); return null; }
    let answered = page.waitForResponse((r) => r.url().includes('/rpc/build_data_compare_script'));
    await create.click();
    let body = await (await answered).json();
    const box = page.getByRole('dialog').getByRole('checkbox', {name: /^Delete/});
    if (deletes && (await box.isEnabled()) && !(await box.isChecked())) {
        answered = page.waitForResponse((r) => r.url().includes('/rpc/build_data_compare_script'));
        await box.check();
        body = await (await answered).json();
    }
    await page.waitForTimeout(800);
    return body.ok ? body.data.sql : null;
}

/** Opens the script in a console, runs all of it, and commits when offered. */
export async function apply(ctx: Ctx, waitMs = 4000) {
    const {page} = ctx;
    await page.getByRole('dialog').getByRole('button', {name: 'Open in console'}).click();
    await expect(page.getByRole('heading', {name: 'Script for the target'})).toHaveCount(0, {timeout: 30_000});
    await page.waitForTimeout(2500);
    await page.locator('.monaco-editor:visible').first().click({position: {x: 300, y: 12}});
    await page.keyboard.press('ControlOrMeta+Shift+Enter');
    await page.waitForTimeout(waitMs);
    await ctx.shot('after-run-all');
    const commit = page.getByRole('button', {name: 'Commit', exact: true});
    if (await commit.isVisible().catch(() => false)) {
        await commit.click();
        await page.waitForTimeout(3000);
        await ctx.shot('after-commit');
    } else log(ctx.name, 'no-commit-button');
}
