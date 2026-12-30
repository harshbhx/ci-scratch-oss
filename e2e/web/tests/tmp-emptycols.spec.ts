import {test} from '@playwright/test';
import fs from 'node:fs';
import path from 'node:path';
import {rpc} from './rpc';

const out = process.env.OUT ?? 'app-out';
const runtimeDir = path.resolve(import.meta.dirname, '../.runtime');
const connections = {
    sqlite: {
        driver: 'sqlite',
        database: path.join(runtimeDir, 'tabularis-e2e.sqlite'),
        save_in_keychain: false,
    },
    mysql: {
        driver: 'mysql',
        host: '127.0.0.1',
        port: 43306,
        username: 'root',
        password: 'tabularis-e2e',
        database: 'tabularis_e2e',
        save_in_keychain: false,
    },
};

for (const [name, params] of Object.entries(connections)) {
    test(`empty result ${name}`, async ({page}) => {
        test.setTimeout(120_000);
        fs.mkdirSync(out, {recursive: true});
        await page.goto('/connections');
        const {id} = await rpc<{id: string}>(page, 'save_connection', {
            name: `empty-${name}`,
            params,
            environment: 'development',
        });
        for (const query of [
            'DROP TABLE IF EXISTS orders',
            'CREATE TABLE orders (id INTEGER PRIMARY KEY, total INTEGER)',
            'INSERT INTO orders VALUES (1, 100)',
        ]) {
            await rpc(page, 'execute_query', {connectionId: id, query, limit: 100, page: 1});
        }
        page.on('response', async (response) => {
            if (/\/rpc\/execute/.test(response.url())) {
                console.log(name, response.url().split('/').pop(), (await response.text()).slice(0, 600));
            }
        });
        await page.goto(`/connections/${id}/editor`);
        await page.waitForFunction(() => Boolean((window as any).__e2e_editor));
        await page.waitForTimeout(3000);
        for (const [shot, sql] of [
            ['one-row', 'SELECT id, total FROM orders;'],
            ['no-rows', 'SELECT id, total FROM orders WHERE id = 0;'],
        ]) {
            await page.evaluate((value) => {
                const editor = (window as any).__e2e_editor;
                editor.setValue(value);
                editor.focus();
            }, sql);
            await page.waitForTimeout(1000);
            await page.keyboard.press('ControlOrMeta+Enter');
            await page.waitForTimeout(5000);
            await page.screenshot({path: path.join(out, `${name}-${shot}.png`)});
            console.log(
                name,
                shot,
                'success-message:',
                await page.getByText('Query executed successfully').count(),
                'column headers:',
                JSON.stringify(await page.locator('th').allInnerTexts()),
            );
        }
    });
}
