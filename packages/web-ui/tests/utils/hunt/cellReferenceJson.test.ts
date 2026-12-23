import {describe, expect, it} from 'vitest';
import {resolveQueryVariables} from '@/utils/notebookVariables';
import type {NotebookCell} from '@/types/notebook';

function resolve(value: unknown): string {
    const cell = {
        id: 'c1',
        type: 'sql',
        content: '',
        result: {columns: ['v'], rows: [[value]], affected_rows: 0},
        executionTime: null,
        isLoading: false,
    } as unknown as NotebookCell;
    return resolveQueryVariables('SELECT * FROM {{cell_1}}', [cell], {dialect: 'mysql'}).sql;
}

describe('cell reference with a structured value', () => {
    it('control: JSON held as text', () => {
        expect(resolve('{"color":"red"}')).toContain(`'{"color":"red"}'`);
    });
    it('writes an object as JSON', () => {
        expect(resolve({color: 'red'})).toContain(`'{"color":"red"}'`);
    });
    it('writes an array as JSON', () => {
        expect(resolve(['a', 'b'])).toContain(`'["a","b"]'`);
    });
});
