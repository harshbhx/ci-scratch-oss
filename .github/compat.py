"""Raw stdout of run_query without page_size must be identical for both binaries."""
import json, os, re, sqlite3, subprocess, sys, tempfile
home = tempfile.mkdtemp(); db = home + "/a.sqlite"
c = sqlite3.connect(db); c.execute("CREATE TABLE t(id INTEGER, v REAL, s TEXT, b BLOB)")
c.executemany("INSERT INTO t VALUES(?,?,?,?)", [(i, i / 8, None if i % 7 == 0 else f'é "{i}"\n\t', bytes([i % 256] * 5)) for i in range(250)]); c.commit(); c.close()
json.dump([{"id": "a", "name": "A", "params": {"driver": "sqlite", "host": None, "port": None, "username": None, "password": None, "database": db}}], open(home + "/connections.json", "w"))
queries = [dict(query=q, **x) for q in ["SELECT * FROM t", "SELECT * FROM t WHERE 0", "SELECT * FROM t LIMIT 3", "PRAGMA table_info(t)", "SELECT 1e300, 1.0, 'x'", "SELEC", "DELETE FROM t"]
           for x in [{}, {"output_format": "toon"}, {"limit": 5}, {"limit": 0}, {"limit": None}, {"limit": "9"}]]
def run(binary):
    lines = [json.dumps({"jsonrpc": "2.0", "id": i, "method": "tools/call", "params": {"name": "run_query", "arguments": dict(connection_id="a", **q)}}) for i, q in enumerate(queries)]
    p = subprocess.run([binary, "--mcp"], input="\n".join(lines) + "\n", capture_output=True, text=True, env=dict(os.environ, TABULARIS_DATA_DIR=home), timeout=300)
    out = re.sub(r'((?:server|fetch)_time_ms\\?"?: )[0-9.e-]+', r"\1T", p.stdout)
    err = re.sub(r'((?:server|fetch)_time_ms\\?\\?"?: )[0-9.e-]+', r"\1T", p.stderr)
    return out, [l for l in err.splitlines() if l.startswith("[MCP] Sending")]
base, head = run(os.path.abspath(sys.argv[1])), run(os.path.abspath(sys.argv[2]))
assert base[0].count("\n") == len(queries), base[0][-500:]
print(len(queries), "calls,", len(base[0]), "bytes; sample:", base[0].splitlines()[2][:300])
for a, b in zip(base[0].splitlines(), head[0].splitlines()): assert a == b, (a[:600], b[:600])
assert base[1] == head[1], "stderr of plain run_query changed"
print("identical")
