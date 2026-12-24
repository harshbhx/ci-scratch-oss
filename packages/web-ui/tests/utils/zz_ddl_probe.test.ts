// Research probe: build the payloads with the same functions the dialogs call.
import {readFileSync, writeFileSync} from 'node:fs';
import {it} from 'vitest';
import {buildColumnDefinition, existingColumnForm} from '../../src/utils/columnTypes';
import {supportsColumnComments} from '../../src/utils/driverCapabilities';
import {generateCreateTableSQL} from '../../src/utils/sqlGenerator';

it('builds the payloads', () => {
    const input = JSON.parse(readFileSync('/tmp/ddl/in.json', 'utf8'));
    const edit: Record<string, unknown> = {};
    for (const [name, column] of Object.entries<any>(input.edit)) {
        // ModifyColumnModal: form from the column, user changes the name only.
        const form = existingColumnForm(column, input.dataTypes, supportsColumnComments(input.capabilities));
        edit[name] = {
            old: buildColumnDefinition(form),
            new: buildColumnDefinition(
                name.endsWith('_comment') ? {...form, comment: 'note'} : {...form, name: 'v2'},
            ),
        };
    }
    const gen: Record<string, string[]> = {};
    for (const [name, tables] of Object.entries<any[]>(input.gen)) {
        // GenerateSQLModal, "Create" tab.
        gen[name] = tables.map((t) =>
            generateCreateTableSQL(
                t.name,
                t.columns.map((c: any) => ({...c, default_value: c.default_value ?? null})),
                t.foreignKeys,
                t.indexes,
                input.capabilities,
                undefined,
                undefined,
            ),
        );
    }
    // CreateTableModal's inline mapping (copied): k TEXT, primary key, NOT NULL.
    const createTextPk = [
        {name: 'k', data_type: 'TEXT', is_nullable: false, is_pk: true, is_auto_increment: false, default_value: null},
        {name: 'v', data_type: 'TEXT', is_nullable: true, is_pk: false, is_auto_increment: false, default_value: null},
    ];
    writeFileSync('/tmp/ddl/out.json', JSON.stringify({edit, gen, createTextPk}, null, 2));
});
