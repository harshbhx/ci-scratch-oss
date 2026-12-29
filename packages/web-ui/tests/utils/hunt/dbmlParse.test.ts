import {createRequire} from 'node:module';
import {describe, expect, it} from 'vitest';
import {generateDbml} from '@/utils/schemaExport';

const {Parser} = createRequire('/tmp/dbml/index.js')('@dbml/core');

describe('every exported type is read back unchanged', () => {
    it.each([
        'int', 'varchar(255)', 'decimal(10,2)', 'decimal(10, 2)', 'int[]', 'text[][]', 'public.mood',
        'int unsigned', 'bigint(20) unsigned', 'double precision', 'timestamp(6) without time zone',
        "enum('new','paid')", `enum('5" pipe','6" pipe')`, `enum('say "hi"')`, `enum('a\\b')`,
        `enum('a\\\\b c')`, `enum('it''s')`, 'array<string>', 'record<person>',
        'LowCardinality(Nullable(String))', 'geometry(Point,4326)',
    ])('%s', (type) => {
        const dbml = generateDbml(
            [{id: 't', position: {x: 0, y: 0}, data: {label: 't', columns: [{name: 'c', type}]}}],
            [],
        );
        const db = new Parser().parse(dbml, 'dbmlv2');
        const read = db.schemas[0].tables[0].fields[0].type.type_name;
        expect(read.replace(/\s*,\s*/g, ',')).toBe(type.replace(/\s*,\s*/g, ','));
    });
});
