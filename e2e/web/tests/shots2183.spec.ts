import {expect, test} from '@playwright/test';

const out = (name: string) => `e2e/web/.shots/${name}.png`;

// The community popup would cover the client list in the screenshots.
const hidePopups = (page: import('@playwright/test').Page) =>
    page.evaluate(() => {
        for (const node of document.querySelectorAll<HTMLElement>('div')) {
            if (
                getComputedStyle(node).position === 'fixed' &&
                node.textContent?.includes('Discord community')
            ) {
                node.style.display = 'none';
            }
        }
    });

test('web session shows the manual command', async ({page}) => {
    await page.setViewportSize({width: 1400, height: 900});
    await page.goto('/mcp');
    await expect(page.getByText('Database skill').first()).toBeVisible();
    await hidePopups(page);
    await page.screenshot({path: out('web-setup')});
    await page.getByRole('button', {name: 'Install skill'}).nth(1).click();
    await expect(page.getByRole('dialog', {name: 'Database skill'})).toContainText(
        'npx skills add',
    );
    await page.screenshot({path: out('web-dialog')});
});

type State = 'missing' | 'current' | 'update_available' | 'modified' | 'unknown';

for (const state of ['missing', 'current', 'update_available', 'modified', 'unknown'] as State[]) {
    test(`desktop with a ${state} skill (mocked host)`, async ({browser}) => {
        const context = await browser.newContext({viewport: {width: 1400, height: 900}});
        const page = await context.newPage();
        page.on('pageerror', (error) => console.log('PAGEERROR', error.message));
        await page.addInitScript((skillState: string) => {
            const clients = [
                [
                    'claude',
                    'Claude Desktop',
                    'file',
                    '/Users/dev/Library/Application Support/Claude/claude_desktop_config.json',
                    false,
                ],
                ['claude_code', 'Claude Code', 'command', '/Users/dev/.claude.json', true],
                ['codex', 'Codex', 'command', '/Users/dev/.codex/config.toml', false],
                ['cursor', 'Grok Build (Cursor)', 'file', '/Users/dev/.cursor/mcp.json', false],
            ].map(([client_id, client_name, client_type, config_path, installed]) => ({
                client_id,
                client_name,
                client_type,
                config_path,
                installed,
                executable_path: '/Applications/Tabularis.app/Contents/MacOS/tabularis',
                manual_command: null,
            }));
            const w = window as unknown as Record<string, unknown>;
            let callbacks = 0;
            w.isTauri = true;
            w.__TAURI_EVENT_PLUGIN_INTERNALS__ = {unregisterListener: () => {}};
            w.__TAURI_OS_PLUGIN_INTERNALS__ = {
                platform: 'macos',
                os_type: 'macos',
                family: 'unix',
                eol: '\n',
                arch: 'aarch64',
                version: '15',
                exe_extension: '',
            };
            w.__TAURI_INTERNALS__ = {
                metadata: {
                    currentWindow: {label: 'main'},
                    currentWebview: {label: 'main', windowLabel: 'main'},
                },
                transformCallback: () => ++callbacks,
                unregisterCallback: () => {},
                convertFileSrc: (path: string) => path,
                invoke: async (command: string, args: Record<string, string>) => {
                    const fallback = async () => {
                        const session = await (await fetch('/api/v1/session')).json();
                        const response = await fetch(`/api/v1/rpc/${command}`, {
                            method: 'POST',
                            headers: {
                                'content-type': 'application/json',
                                'x-tabularis-csrf': session.csrfToken,
                            },
                            body: JSON.stringify(args && Object.keys(args).length ? args : null),
                        });
                        const envelope = await response.json().catch(() => null);
                        if (envelope?.ok) return envelope.data;
                        return /^(get|list|fetch)_/.test(command) ? [] : null;
                    };
                    if (command === 'get_mcp_status') return clients;
                    if (command === 'inspect_agent_skill') {
                        const folder = {
                            claude_code: '.claude',
                            codex: '.agents',
                            cursor: '.cursor',
                        }[args.clientId];
                        const root = args.scope === 'project' ? args.projectDir : '/Users/dev';
                        const skill = [
                            '---',
                            'name: tabularis-database',
                            '---',
                            '',
                            '# Tabularis database access',
                            '',
                            'Use the Tabularis MCP tools for the requested database work.',
                        ].join('\n');
                        const differs = !['missing', 'current'].includes(skillState);
                        const recorded = ['current', 'update_available', 'modified'];
                        return {
                            installed_revision: recorded.includes(skillState)
                                ? skillState === 'current'
                                    ? 2
                                    : 1
                                : null,
                            available_revision: 2,
                            diff: differs
                                ? {
                                      installed:
                                          skillState === 'update_available'
                                              ? skill
                                              : `${skill}\nMy own note: always ask before DELETE.`,
                                      bundled: `${skill}\nPreview changes before running them.`,
                                  }
                                : null,
                            shared_with:
                                skillState === 'update_available' && args.clientId === 'codex'
                                    ? ['claude_code']
                                    : skillState === 'update_available' &&
                                        args.clientId === 'claude_code'
                                      ? ['codex']
                                      : [],
                            destination: `${root}/${folder}/skills/tabularis-database/SKILL.md`,
                            linked_to: null,
                            state: skillState,
                            existing_digest: skillState === 'missing' ? null : 'abc',
                        };
                    }
                    if (command === 'plugin:dialog|open') return '/Users/dev/my project';
                    if (command.startsWith('plugin:event|')) return 1;
                    if (command.startsWith('plugin:')) return null;
                    return fallback();
                },
            };
        }, state);
        await page.goto('/mcp');
        await page.screenshot({path: out(`desktop-${state}-loading`)});
        await expect(page.getByText('Database skill').first()).toBeVisible({timeout: 20_000});
        await hidePopups(page);
        await page.screenshot({path: out(`desktop-${state}-setup`)});
        const action = {
            missing: 'Install skill',
            current: 'Install skill',
            update_available: 'Update skill',
            modified: 'Review skill',
            unknown: 'Review skill',
        }[state];
        await page.getByRole('button', {name: action}).nth(1).click();
        const dialog = page.getByRole('dialog', {name: 'Database skill'});
        await expect(dialog).toContainText('.agents/skills');
        if (!['missing', 'current'].includes(state)) {
            await expect(dialog.locator('.monaco-diff-editor').first()).toBeVisible({
                timeout: 30_000,
            });
            await page.waitForTimeout(1500);
        }
        await page.screenshot({path: out(`desktop-${state}-dialog`)});
        if (state === 'missing') {
            await dialog.getByRole('radio', {name: 'One project'}).check();
            await dialog.getByRole('button', {name: 'Browse…'}).click();
            await expect(dialog).toContainText('my project/.agents');
            await page.screenshot({path: out('desktop-project-dialog')});
        }
        await context.close();
    });
}
