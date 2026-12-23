import {readFileSync, readdirSync} from 'node:fs';
import {describe, expect, it} from 'vitest';
import type {ExplainNode} from '../../src/types';
import {parseMysqlJson} from '../../src/parsers/mysql';

const dir = '/tmp/plans';
const flatten = (node: ExplainNode): ExplainNode[] => [node, ...node.children.flatMap(flatten)];
const outline = (node: ExplainNode, depth = 0): string =>
    [
        `${'  '.repeat(depth)}${node.node_type} [${node.relation ?? ''}]`,
        ...node.children.map((child) => outline(child, depth + 1)),
    ].join('\n');

/** Every base table named anywhere in the server's document. */
function serverTables(value: unknown): string[] {
    if (Array.isArray(value)) return value.flatMap(serverTables);
    if (typeof value !== 'object' || value === null) return [];
    return Object.entries(value).flatMap(([key, child]) =>
        key === 'table_name' && typeof child === 'string' && !child.startsWith('<')
            ? [child]
            : serverTables(child),
    );
}

describe('plans captured from a server', () => {
    it.each(readdirSync(dir).sort())('%s shows every table', (file) => {
        const raw = readFileSync(`${dir}/${file}`, 'utf8');
        const root = parseMysqlJson(raw).root;
        console.log(`${file}\n${raw}\n${outline(root)}`);
        const shown = flatten(root).map((node) => node.relation);
        expect(shown).toEqual(expect.arrayContaining(serverTables(JSON.parse(raw))));
    });
});
