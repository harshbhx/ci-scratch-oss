import {expect, test} from '@playwright/test';
import {execFileSync, spawn} from 'node:child_process';
import path from 'node:path';
import readline from 'node:readline';
import {rpc} from './rpc';

const root = path.resolve(import.meta.dirname, '../../..');
const run = path.join(root, 'e2e/web/.runtime');
const psql = (sql: string) =>
    execFileSync('psql', ['-h', '127.0.0.1', '-p', '45432', '-U', 'postgres', '-d', 'tabularis_e2e', '-Atc', sql]).toString().trim();
const rows = () => psql('SELECT * FROM customers ORDER BY id');

/** One run_query of an agent, in a process of its own. */
async function agent(id: string, query: string): Promise<any> {
    const child = spawn(path.join(root, 'src-tauri/target/debug/tabularis'), ['--mcp'], {
        env: {
            ...process.env,
            HOME: path.join(run, 'home'),
            XDG_CONFIG_HOME: path.join(run, 'config'),
            XDG_DATA_HOME: path.join(run, 'data'),
            TABULARIS_SECRET_STORE: 'file',
            TABULARIS_SECRET_STORE_PATH: path.join(run, 'secrets-mcp.json'),
            TABULARIS_SECRET_KEY: '0'.repeat(64),
            TABULARIS_DISABLE_PLUGIN_AUTO_INSTALL: '1',
        },
        stdio: ['pipe', 'pipe', 'inherit'],
    });
    const lines = readline.createInterface({input: child.stdout})[Symbol.asyncIterator]();
    const call = async (method: string, params: unknown) => {
        child.stdin.write(JSON.stringify({jsonrpc: '2.0', id: 1, method, params}) + '\n');
        return JSON.parse((await lines.next()).value);
    };
    await call('initialize', {});
    const answer = await call('tools/call', {name: 'run_query', arguments: {connection_id: id, query}});
    child.stdin.end();
    return answer;
}

test('undo an agent write', async ({page}) => {
    test.setTimeout(180_000);
    page.setDefaultTimeout(30_000);
    await page.setViewportSize({width: 1360, height: 860});
    psql(`DROP TABLE IF EXISTS customers;
        CREATE TABLE customers (id int PRIMARY KEY, name text, country text, email text UNIQUE);
        INSERT INTO customers SELECT g, 'customer ' || g, 'FR', 'c' || g || '@example.com' FROM generate_series(1, 5) g`);
    const before = rows();
    await page.goto('/connections');
    const saved = await rpc<{id: string}>(page, 'save_connection', {
        name: 'Shop',
        params: {driver: 'postgresql', host: '127.0.0.1', port: 45432, username: 'postgres',
            password: 'unused', database: 'tabularis_e2e', ssl_mode: 'disable', save_in_keychain: false},
    });
    await page.reload();
    await page.locator(`[data-connection-id="${saved.id}"]`).getByRole('button', {name: 'Connect', exact: true}).click();
    await expect(page).toHaveURL(/editor/, {timeout: 20_000});

    const approved = async (sql: string) => {
        const answer = agent(saved.id, sql);
        await page.getByRole('button', {name: 'Approve', exact: true}).click({timeout: 60_000});
        const result = await answer;
        console.log('agent:', JSON.stringify(result));
        expect(result.error).toBeFalsy();
    };
    const openActivity = async () => {
        await page.locator('a[href$="/mcp"]').first().click();
        await page.getByRole('button', {name: 'Activity', exact: true}).click();
    };
    const undoButton = page.getByRole('button', {name: 'Undo write', exact: true});

    const popup = page.getByText('Brand-new Discord community!').locator('xpath=ancestor::*[.//button][1]').getByRole('button').first();
    if (await popup.isVisible()) await popup.click();

    await approved("UPDATE customers SET country = 'DE' WHERE country = 'FR'");
    expect(rows()).not.toBe(before);
    await openActivity();
    await expect(undoButton).toHaveCount(1);
    await page.screenshot({path: path.join(run, 'shot-entry.png')});
    await undoButton.click();
    await page.getByRole('button', {name: 'Restore rows', exact: true}).click();
    await expect(page.getByText('Rows restored: 5')).toBeVisible();
    await page.screenshot({path: path.join(run, 'shot-undone.png')});
    expect(rows()).toBe(before);
    await page.getByRole('button', {name: 'OK', exact: true}).click();
    await expect(undoButton).toHaveCount(0);

    await approved('DELETE FROM customers WHERE id <= 3');
    expect(psql('SELECT count(*) FROM customers')).toBe('2');
    psql("INSERT INTO customers VALUES (2, 'someone new', 'IT', 'new@example.com')");
    const changed = rows();
    await page.getByRole('button', {name: 'Refresh', exact: true}).first().click();
    await undoButton.click();
    await page.getByRole('button', {name: 'Restore rows', exact: true}).click();
    await expect(page.getByRole('alert').getByText('id = 2', {exact: true})).toBeVisible();
    await page.screenshot({path: path.join(run, 'shot-conflict.png')});
    expect(rows()).toBe(changed);
});
