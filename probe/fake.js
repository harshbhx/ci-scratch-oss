const fs = require('fs'), path = require('path');
fs.appendFileSync(path.join(__dirname, 'started.log'), JSON.stringify({argv: process.argv.slice(2), TABULARIS_EXECUTABLE: process.env.TABULARIS_EXECUTABLE || null}) + '\n');
require('readline').createInterface({input: process.stdin}).on('line', (l) => {
  const m = JSON.parse(l);
  if (m.id === undefined) return;
  const result = m.method === 'initialize'
    ? {protocolVersion: m.params.protocolVersion, capabilities: {tools: {}}, serverInfo: {name: 'fake', version: '1'}}
    : m.method === 'tools/list' ? {tools: []} : {};
  process.stdout.write(JSON.stringify({jsonrpc: '2.0', id: m.id, result}) + '\n');
});
