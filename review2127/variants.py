U = 'packages/web-ui/src/utils/'


def sub(src, dst, old, new):
    text = open(src).read()
    assert old in text, (src, old)
    open(dst, 'w').write(text.replace(old, new))


# variant: on dialects with # comments, read only the comment-blanked text
sub(U + 'columnEditability.ts', 'review2127/columnEditability.ts',
    'const readings = [sql, maskSqlComments(sql, optionsFor(dialect)).text].flatMap((text) =>',
    'const options = optionsFor(dialect);\n'
    '    const masked = maskSqlComments(sql, options).text;\n'
    '    const readings = (options.hashComments ? [masked] : [sql, masked]).flatMap((text) =>')
sub(U + 'resultForeignKeys.ts', 'review2127/resultForeignKeys.ts',
    ': [sql, blankComments(sql, dialect)].every(',
    ': (optionsFor(dialect).hashComments ? [blankComments(sql, dialect)] : [sql, blankComments(sql, dialect)]).every(')
# mutations: undo each source change on its own
sub(U + 'resultForeignKeys.ts', 'review2127/mutA.ts',
    'stripSqlNoise(blankComments(sql, dialect))', 'stripSqlNoise(sql)')
sub(U + 'resultForeignKeys.ts', 'review2127/mutB.ts',
    '[sql, blankComments(sql, dialect)].every(', '[sql].every(')
