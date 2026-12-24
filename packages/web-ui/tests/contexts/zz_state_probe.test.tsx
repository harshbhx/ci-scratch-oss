import {describe, it, expect, vi, beforeEach} from 'vitest';
import {renderHook, waitFor, act} from '@testing-library/react';
import React from 'react';
import {DatabaseProvider} from '@/contexts/DatabaseProvider';
import {EditorProvider} from '@/contexts/EditorProvider';
import {TransactionGuardContext} from '@/contexts/TransactionGuardContext';
import {PlatformCapabilitiesContext} from '@/contexts/PlatformCapabilitiesContext';
import {useDatabase} from '@/hooks/useDatabase';
import {useEditor} from '@/hooks/useEditor';
import {useOpenConnectionInNewWindow} from '@/hooks/useOpenConnectionInNewWindow';
import {KeybindingsProvider} from '@/contexts/KeybindingsProvider';
import {useKeybindings} from '@/hooks/useKeybindings';

// Fake backend shared by every "window": it stores what the real commands store.
const disk = new Map<string, string>();
const saves: {connectionId: string; queries: string[]}[] = [];
let loadFails = false;
let keybindingsLoadFails = false;
let keybindingsDisk: Record<string, unknown> = {};

const connections = ['A', 'B'].map((id) => ({
    id,
    name: id,
    params: {driver: 'mysql', host: 'h', database: id.toLowerCase()},
}));
const manifest = {
    id: 'mysql',
    name: 'MySQL',
    version: '1.0.0',
    description: '',
    default_port: 3306,
    capabilities: {schemas: false, views: false, routines: false, identifier_quote: '`'},
};

async function backend(command: string, args: any): Promise<any> {
    switch (command) {
        case 'get_connections':
            return connections;
        case 'get_connections_with_groups':
            return {connections, groups: []};
        case 'get_driver_manifest':
            return manifest;
        case 'open_saved_connection':
            return 'ok';
        case 'load_editor_preferences': {
            if (loadFails) throw new Error('EOF while parsing a string');
            const raw = disk.get(args.connectionId);
            return raw ? JSON.parse(raw) : null;
        }
        case 'save_editor_preferences':
            disk.set(args.connectionId, JSON.stringify(args.preferences));
            saves.push({
                connectionId: args.connectionId,
                queries: args.preferences.tabs.map((t: any) => t.query),
            });
            return null;
        case 'get_keybindings':
            if (keybindingsLoadFails) throw new Error('expected value at line 1 column 1');
            return keybindingsDisk;
        case 'save_keybindings':
            keybindingsDisk = args.keybindings;
            return null;
        case 'get_tables':
        case 'get_views':
        case 'get_routines':
        case 'get_triggers':
        case 'get_registered_drivers':
        case 'get_open_connections':
        case 'get_schemas':
            return [];
        default:
            return null;
    }
}

vi.mock('@tauri-apps/api/core', () => ({
    invoke: vi.fn(),
    isTauri: vi.fn(() => false),
}));
vi.mock('@tauri-apps/api/event', () => ({listen: vi.fn(() => Promise.resolve(() => {}))}));
vi.mock('@/utils/autocomplete', () => ({clearAutocompleteCache: vi.fn()}));
vi.mock('@/hooks/useTabularisClient', () => {
    const client = {
        call: (command: string, request: unknown) => backend(command, request),
        subscribe: vi.fn(() => Promise.resolve(() => {})),
    };
    return {useTabularisClient: () => client};
});
vi.mock('@/hooks/useSettings', () => {
    const value = {settings: {activeExternalDrivers: []}, updateSetting: vi.fn(), isLoading: false};
    return {useSettings: () => value};
});

const platform = {openConnectionRoute: vi.fn(async () => {}), closeRoute: vi.fn(async () => {})};
const guard = {guardTabs: (_tabs: unknown, run: () => void) => run()};

const appWindow = () => {
    const wrapper = ({children}: {children: React.ReactNode}) => (
        <PlatformCapabilitiesContext.Provider value={platform as any}>
            <TransactionGuardContext.Provider value={guard as any}>
                <DatabaseProvider>
                    <EditorProvider>{children}</EditorProvider>
                </DatabaseProvider>
            </TransactionGuardContext.Provider>
        </PlatformCapabilitiesContext.Provider>
    );
    return renderHook(
        () => ({db: useDatabase(), editor: useEditor(), openInNewWindow: useOpenConnectionInNewWindow()}),
        {wrapper},
    );
};
type Win = ReturnType<typeof appWindow>;

const stored = (id: string): string[] =>
    JSON.parse(disk.get(id) ?? '{"tabs":[]}').tabs.map((t: any) => t.query);

async function connect(win: Win, id: string) {
    await act(async () => {
        await win.result.current.db.loadConnections();
        await win.result.current.db.connect(id);
    });
    await waitFor(() => {
        expect(win.result.current.db.activeConnectionId).toBe(id);
        expect(win.result.current.editor.tabs.length).toBeGreaterThan(0);
        expect(win.result.current.editor.tabs.every((t) => t.connectionId === id)).toBe(true);
    });
}

async function type(win: Win, sql: string) {
    await act(async () => {
        const {tabs, updateTab} = win.result.current.editor;
        updateTab(tabs[0].id, {query: sql});
    });
    await waitFor(() => expect(saves.at(-1)?.queries[0]).toBe(sql));
}

const OLD = 'SELECT 1; -- typed in the main window';
const NEW = 'SELECT 2; -- an hour of work typed in the connection window';

async function scenario(mainKeepsB: boolean) {
    const main = appWindow();
    if (mainKeepsB) await connect(main, 'B');
    await connect(main, 'A');
    await type(main, OLD);

    // "Open in new window" on A: the real hook, which detaches A from main.
    await act(async () => {
        await main.result.current.openInNewWindow('A', 'A');
    });
    expect(main.result.current.db.openConnectionIds).toEqual(mainKeepsB ? ['B'] : []);

    const second = appWindow();
    await connect(second, 'A');
    expect(second.result.current.editor.tabs[0].query).toBe(OLD);
    await type(second, NEW);
    second.unmount(); // the user closes the connection window
    expect(stored('A')).toEqual([NEW]);

    // Later the user opens A again from the main window.
    await connect(main, 'A');
    return main;
}

beforeEach(() => {
    disk.clear();
    saves.length = 0;
    loadFails = false;
    keybindingsLoadFails = false;
    keybindingsDisk = {};
    localStorage.clear();
});

describe('connection window, then reconnect in the main window', () => {
    it('EFFECT main kept another connection open: the window SQL survives', async () => {
        const main = await scenario(true);
        console.log('shown in main:', main.result.current.editor.tabs.map((t) => t.query));
        console.log('stored for A :', stored('A'));
        expect(stored('A')).toEqual([NEW]);
    });

    it('CONTROL main had only A: the window SQL survives', async () => {
        const main = await scenario(false);
        expect(main.result.current.editor.tabs[0].query).toBe(NEW);
        expect(stored('A')).toEqual([NEW]);
    });

    it('EFFECT no detach: disconnect A, use it in a window, reconnect in main', async () => {
        const main = appWindow();
        await connect(main, 'B');
        await connect(main, 'A');
        await type(main, OLD);
        await act(async () => {
            await main.result.current.db.disconnect('A');
        });
        const second = appWindow();
        await connect(second, 'A');
        await type(second, NEW);
        second.unmount();
        await connect(main, 'A');
        console.log('stored for A :', stored('A'));
        expect(stored('A')).toEqual([NEW]);
    });
});

describe('unreadable tab file', () => {
    const file = JSON.stringify({
        tabs: [{id: 't1', title: 'Console', type: 'console', query: NEW, connectionId: 'A'}],
        active_tab_id: 't1',
    });

    it('EFFECT a failed load must not replace the file', async () => {
        disk.set('A', file);
        loadFails = true;
        const main = appWindow();
        await connect(main, 'A');
        await act(async () => {});
        console.log('saves after failed load:', JSON.stringify(saves));
        console.log('file now:', disk.get('A'));
        expect(disk.get('A')).toBe(file);
    });

    it('CONTROL a good load keeps the tab', async () => {
        disk.set('A', file);
        const main = appWindow();
        await connect(main, 'A');
        expect(stored('A')).toEqual([NEW]);
    });
});

describe('unreadable keybindings file', () => {
    const run = async (fails: boolean) => {
        keybindingsDisk = {mine: {mac: {key: 'a'}, win: {key: 'a'}}};
        keybindingsLoadFails = fails;
        const hook = renderHook(useKeybindings, {
            wrapper: ({children}: {children: React.ReactNode}) => (
                <KeybindingsProvider>{children}</KeybindingsProvider>
            ),
        });
        await act(async () => {});
        await act(async () => {
            await hook.result.current.saveOverride('other', {key: 'b'} as any, {key: 'b'} as any);
        });
        return Object.keys(keybindingsDisk);
    };

    it('CONTROL a good load keeps the old shortcut', async () => {
        expect(await run(false)).toEqual(['mine', 'other']);
    });
    it('EFFECT a failed load must not drop the old shortcut', async () => {
        expect(await run(true)).toEqual(['mine', 'other']);
    });
});
