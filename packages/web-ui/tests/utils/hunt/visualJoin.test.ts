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
