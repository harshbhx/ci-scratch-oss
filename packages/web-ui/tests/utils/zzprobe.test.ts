import {it} from 'vitest';
import {followableSources} from '@/utils/resultForeignKeys';
import {buildJoinEditModel, getSourceTableKey, isSelectStatement} from '@/utils/columnEditability';
import {extractTableName, splitQueries} from '@/utils/sql';
import {resolveSqlSyntax} from '@/utils/sqlSyntax';

const mysql = resolveSqlSyntax({sql_dialect: 'mysql'});
const plugin = resolveSqlSyntax({sql_syntax: {hash_comments: true}});
const pg = resolveSqlSyntax({sql_dialect: 'postgres'});
const base = {schema: 'shop', table: 'orders', column: 'user_id'};
const O = {...base, table_alias: 'o'};
const V = {...base, table_alias: 'v'};
const N = {...base, table_alias: undefined};

const cases: [string, typeof mysql, typeof O | typeof N, string][] = [
    ['apostrophe + later string', mysql, O, "# it's a note\nSELECT o.user_id FROM orders o WHERE o.status = 'open'"],
    ['control no apostrophe', mysql, O, "# its a note\nSELECT o.user_id FROM orders o WHERE o.status = 'open'"],
    ['apostrophe no later string', mysql, O, "# it's a note\nSELECT o.user_id FROM orders o"],
    ['apostrophe + string noalias', plugin, N, "# it's a note\nSELECT user_id FROM orders WHERE status = 'open'"],
    ['dquote in # comment + later dquote', mysql, O, '# 5" pipe\nSELECT o.user_id FROM orders o WHERE o.status = "open"'],
    ['slash-star inside # comment', mysql, O, '# /*\nSELECT o.user_id FROM orders o\n# */'],
    ['mid-query apostrophe comment', mysql, O, "SELECT o.user_id # it's\nFROM orders o WHERE o.status = 'open'"],
    ['# select in comment', mysql, O, '# select buyers\nSELECT o.user_id FROM orders o'],
    ['-- select in comment', mysql, O, '-- select buyers\nSELECT o.user_id FROM orders o'],
    ['# table in comment', mysql, O, '# orders table\nSELECT o.user_id FROM orders o'],
    ['view leading comment', mysql, V, '# FROM orders v\nSELECT v.user_id FROM v_swap_d v'],
    ['view middle comment', mysql, V, 'SELECT v.user_id\n# FROM orders v\nFROM v_swap_d v'],
    ['view trailing comment', mysql, V, '# c\nSELECT v.user_id FROM v_swap_d v # , orders v'],
    ['view comment with apostrophe', mysql, V, "# it's FROM orders v\nSELECT v.user_id FROM v_swap_d v WHERE 1 = '1'"],
    ['view exec comment', mysql, V, '# c\nSELECT v.user_id FROM v_swap_d v /*! , orders v */'],
    ['view # inside string', mysql, V, "# c\nSELECT v.user_id, '#' AS h, 'FROM orders v' FROM v_swap_d v"],
    ['view noalias # leading', plugin, N, '# FROM orders\nSELECT user_id FROM v_swap_d'],
    ['view noalias # trailing', plugin, N, 'SELECT user_id FROM v_swap_d # , orders'],
    ['noalias dquote string (bot)', plugin, N, 'SELECT user_id, "x FROM orders" FROM v_swap_d'],
    ['pg leading #', pg, O, '# c\nSELECT o.user_id FROM orders o'],
    ['pg #> operator', pg, O, "SELECT o.user_id, o.d #> '{a}' FROM orders o"],
    ['pg noalias # operator', pg, N, 'SELECT user_id, 1 # 2 FROM orders'],
    ['paren after # comment', mysql, O, '# c\n(SELECT o.user_id FROM orders o)'],
];

it('probe', () => {
    for (const [name, dialect, source, sql] of cases) {
        const got = followableSources(sql, [source], 'shop', dialect);
        const state = got === undefined ? 'OFF' : got[0] ? 'LINK' : 'null';
        process.stdout.write(`PROBE | ${name} | ${state} | ${JSON.stringify(sql)}\n`);
    }
    const q = "# it's a note\nSELECT o.user_id FROM orders o WHERE o.status = 'open';";
    process.stdout.write(`PROBE | split | ${JSON.stringify(splitQueries(q, mysql))}\n`);
    process.stdout.write(`PROBE | extractTableName | ${extractTableName(q, 'shop')}\n`);
    process.stdout.write(`PROBE | isSelectStatement | ${isSelectStatement('# c\nSELECT 1')}\n`);
});

it('probe extra', () => {
    for (const sql of [
        '# no union here\nSELECT o.user_id FROM orders o',
        '-- no union here\nSELECT o.user_id FROM orders o',
        '-- orders table\nSELECT o.user_id FROM orders o',
        '# /*\nSELECT o.user_id FROM orders o',
    ]) {
        const got = followableSources(sql, [O], 'shop', mysql);
        const state = got === undefined ? 'OFF' : got[0] ? 'LINK' : 'null';
        process.stdout.write(`PROBE2 | ${state} | ${JSON.stringify(sql)}\n`);
    }
    const col = (name: string, is_pk = false) => ({
        name,
        data_type: 'int',
        is_pk,
        is_nullable: !is_pk,
        is_auto_increment: false,
    });
    const src = (table: string, column: string, table_alias: string) => ({
        schema: 'shop',
        table,
        column,
        table_alias,
    });
    const sources = [src('orders', 'id', 'o'), src('orders', 'total', 'o'), src('users', 'id', 'u'), src('users', 'name', 'u')];
    const tables = new Map([
        [getSourceTableKey(sources[0]), {columns: [col('id', true), col('total')]}],
        [getSourceTableKey(sources[2]), {columns: [col('id', true), col('name')]}],
    ]);
    const join = 'SELECT o.id, o.total, u.id, u.name FROM orders o JOIN users u ON u.id = o.id';
    for (const sql of [join, `# c\n${join}`]) {
        const model = buildJoinEditModel({
            columns: ['id', 'total', 'uid', 'name'],
            sources,
            sql,
            tables,
            viewNames: new Set(),
            contextSchemas: ['shop'],
        });
        process.stdout.write(`PROBE2 | join ${JSON.stringify(sql.slice(0, 8))} | ${model ? JSON.stringify(model.columns ?? model) : 'null'}\n`);
    }
});
