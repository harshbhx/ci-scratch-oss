import {expect, test, type Page} from '@playwright/test';
import path from 'node:path';
import {rpc} from './rpc';

const text = (p: Page) => p.evaluate(() => (window as any).__e2e_editor?.getValue() ?? null);

async function type(p: Page, sql: string) {
    await expect.poll(() => p.evaluate(() => Boolean((window as any).__e2e_editor))).toBe(true);
    await p.waitForTimeout(1000);
    await p.evaluate(() => {
        const e = (window as any).__e2e_editor;
        e.updateOptions({quickSuggestions: false, suggestOnTriggerCharacters: false});
        e.setValue('');
        e.focus();
    });
    await p.keyboard.type(sql);
    await p.keyboard.press('Escape');
    await expect.poll(() => text(p)).toBe(sql);
    await p.waitForTimeout(2000);
}

test('lost sql', async ({page, context}) => {
    test.setTimeout(120_000);
    await page.goto('/connections');
    const runtimeDir = path.resolve(import.meta.dirname, '../.runtime');
    const make = (name: string) =>
        rpc<{id: string}>(page, 'save_connection', {
            name,
            params: {
                driver: 'sqlite',
                database: path.join(runtimeDir, 'tabularis-e2e.sqlite'),
                save_in_keychain: false,
            },
        });
    const a = await make('conn-a');
    const b = await make('conn-b');
    await page.reload();
    const saved = async () => {
        const prefs = await rpc<any>(page, 'load_editor_preferences', {connectionId: a.id});
        return (prefs?.tabs ?? []).map((t: any) => t.query);
    };
    const connect = async (id: string) => {
        await page.getByRole('link', {name: /connections/i}).first().click();
        await page
            .locator(`[data-connection-id="${id}"]`)
            .getByRole('button', {name: 'Connect', exact: true})
            .click();
        await expect(page).toHaveURL(/editor/, {timeout: 15_000});
    };
    await connect(b.id);
    await page.waitForTimeout(1500);
    await connect(a.id);
    await type(page, 'SELECT 1');
    console.log('saved after main:', JSON.stringify(await saved()));
    await page.getByRole('link', {name: /connections/i}).first().click();
    await page.locator(`[data-connection-id="${a.id}"]`).click({button: 'right'});
    const opened = context.waitForEvent('page');
    await page.getByText('Open in New Window', {exact: true}).click();
    const win = await opened;
    await expect(win).toHaveURL(/editor/, {timeout: 15_000});
    await expect.poll(() => text(win)).toBe('SELECT 1');
    await type(win, 'SELECT 2');
    console.log('saved after window:', JSON.stringify(await saved()));
    await win.close({runBeforeUnload: true});
    await page.waitForTimeout(2000);
    await page.bringToFront();
    // A closed browser tab leaves the connection open on the server:
    // disconnect it from the card, then connect again.
    await page.getByRole('link', {name: /connections/i}).first().click();
    await page
        .locator(`[data-connection-id="${a.id}"]`)
        .getByRole('button', {name: 'Disconnect', exact: true})
        .click();
    await page.waitForTimeout(1500);
    await connect(a.id);
    console.log('url:', page.url().includes(a.id));
    await page.waitForTimeout(3000);
    console.log('shown in main:', await text(page));
    console.log('saved at the end:', JSON.stringify(await saved()));
    await page.screenshot({path: path.join(runtimeDir, 'test-results-end.png')});
    expect(await text(page)).toBe('SELECT 2');
    expect(await saved()).toEqual(['SELECT 2']);
});

test('single connection keeps its tabs', async ({page}) => {
    test.setTimeout(90_000);
    await page.goto('/connections');
    const runtimeDir = path.resolve(import.meta.dirname, '../.runtime');
    const c = await rpc<{id: string}>(page, 'save_connection', {
        name: 'conn-c',
        params: {driver: 'sqlite', database: path.join(runtimeDir, 'tabularis-e2e.sqlite'), save_in_keychain: false},
    });
    await page.reload();
    const card = page.locator(`[data-connection-id="${c.id}"]`);
    await card.getByRole('button', {name: 'Connect', exact: true}).click();
    await expect(page).toHaveURL(/editor/, {timeout: 15_000});
    await type(page, 'SELECT 5');
    await page.getByRole('link', {name: /connections/i}).first().click();
    await card.getByRole('button', {name: 'Disconnect', exact: true}).click();
    await page.waitForTimeout(1500);
    await card.getByRole('button', {name: 'Connect', exact: true}).click();
    await expect(page).toHaveURL(/editor/, {timeout: 15_000});
    await page.waitForTimeout(3000);
    const prefs = await rpc<any>(page, 'load_editor_preferences', {connectionId: c.id});
    console.log('single shown:', await text(page), 'saved:', JSON.stringify(prefs.tabs.map((t: any) => t.query)));
    expect(await text(page)).toBe('SELECT 5');
    expect(prefs.tabs.map((t: any) => t.query)).toEqual(['SELECT 5']);
});
