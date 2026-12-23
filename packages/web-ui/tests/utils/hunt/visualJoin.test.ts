import {createRequire} from 'node:module';
import {describe, expect, it} from 'vitest';
import {generateFromClause, type QueryEdge, type QueryNode} from '@/utils/visualQuery';

const node = (id: string, label: string): QueryNode => ({
    id,
    data: {label, columns: [], selectedColumns: {}},
});
const edge = (
    id: string,
    source: string,
    sourceHandle: string,
    target: string,
    targetHandle: string,
): QueryEdge => ({id, source, sourceHandle, target, targetHandle, data: {joinType: 'INNER'}});

const nodes = [node('a', 'order_items'), node('b', 'shipments')];
const aliases = {a: 't1', b: 't2', c: 't3'};

describe('generateFromClause with every drawn connection', () => {
    it('control: one connection', () => {
        expect(
            generateFromClause(nodes, [edge('1', 'a', 'order_id', 'b', 'order_id')], aliases),
        ).toContain('t1.order_id = t2.order_id');
    });
    it('uses both connections between two tables', () => {
        const sql = generateFromClause(
            nodes,
            [
                edge('1', 'a', 'order_id', 'b', 'order_id'),
                edge('2', 'a', 'line_no', 'b', 'line_no'),
            ],
            aliases,
        );
        expect(sql).toContain('t1.order_id = t2.order_id');
        expect(sql).toContain('t1.line_no = t2.line_no');
    });
    it('uses the connection that closes a triangle', () => {
        const sql = generateFromClause(
            [...nodes, node('c', 'returns')],
            [
                edge('1', 'a', 'order_id', 'b', 'order_id'),
                edge('2', 'b', 'id', 'c', 'shipment_id'),
                edge('3', 'a', 'id', 'c', 'item_id'),
            ],
            aliases,
        );
        expect(sql).toContain('t2.id = t3.shipment_id');
        expect(sql).toContain('t1.id = t3.item_id');
    });
});

describe('the generated query on SQLite', () => {
    const {DatabaseSync} = createRequire(import.meta.url)('node:sqlite');
    const db = new DatabaseSync(':memory:');
    db.exec(`CREATE TABLE order_items (order_id INT, line_no INT);
        CREATE TABLE shipments (order_id INT, line_no INT);
        INSERT INTO order_items VALUES (1, 1), (1, 2);
        INSERT INTO shipments VALUES (1, 1), (1, 2);`);
    const count = (from: string): number => db.prepare(`SELECT 1 ${from}`).all().length;

    it('control: a join on both columns gives one row per item', () => {
        expect(
            count(
                'FROM order_items a JOIN shipments b ON a.order_id = b.order_id AND a.line_no = b.line_no',
            ),
        ).toBe(2);
    });
    it('gives one row per item', () => {
        const from = generateFromClause(
            nodes,
            [
                edge('1', 'a', 'order_id', 'b', 'order_id'),
                edge('2', 'a', 'line_no', 'b', 'line_no'),
            ],
            aliases,
        );
        expect(count(from)).toBe(2);
    });
});
