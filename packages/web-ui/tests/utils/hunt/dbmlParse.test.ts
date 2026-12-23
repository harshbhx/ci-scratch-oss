import {createRequire} from 'node:module';
import {describe, expect, it} from 'vitest';
import {formatColumnType, type ColumnTypeParts} from '@/utils/columnType';
import {generateDbml} from '@/utils/schemaExport';

const {Parser} = createRequire('/tmp/dbml/index.js')('@dbml/core');

/** The type name @dbml/core reads back, or the parser's own complaint. */
function readBack(column: ColumnTypeParts): string {
    const dbml = generateDbml(
        [
            {
                id: 't',
                position: {x: 0, y: 0},
                data: {label: 't', columns: [{name: 'c', type: formatColumnType(column)}]},
            },
        ],
        [],
    );
    try {
        const db = new Parser().parse(dbml, 'dbmlv2');
        return db.schemas[0].tables[0].fields[0].type.type_name;
    } catch (error) {
        const diags = (error as {diags?: {message: string}[]}).diags;
        return `REJECTED ${dbml} ${diags?.map((d) => d.message).join(' | ') ?? String(error)}`;
    }
}

describe('generateDbml output in the DBML parser', () => {
    it.each([
        [{data_type: 'varchar', full_type: 'varchar(255)'}, 'varchar(255)'],
        [{data_type: 'decimal', full_type: 'decimal(10,2)'}, 'decimal(10,2)'],
        [{data_type: 'int', full_type: 'int unsigned'}, 'int unsigned'],
        [{data_type: 'bigint', full_type: 'bigint(20) unsigned'}, 'bigint(20) unsigned'],
        [{data_type: 'double precision'}, 'double precision'],
        [{data_type: 'timestamp with time zone'}, 'timestamp with time zone'],
        [{data_type: "enum('new','paid')"}, "enum('new','paid')"],
    ])('%o', (column, expected) => {
        expect(readBack(column).replace(/\s*,\s*/g, ',')).toBe(expected);
    });
});

describe('the DBML parser itself', () => {
    it.each(['int unsigned', 'double precision', 'timestamp with time zone'])(
        'control: accepts "%s" once it is quoted',
        (type) => {
            const db = new Parser().parse(`Table t {\n  c "${type}"\n}\n`, 'dbmlv2');
            expect(db.schemas[0].tables[0].fields[0].type.type_name).toBe(type);
        },
    );
});
