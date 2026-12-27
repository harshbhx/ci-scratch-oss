#!/usr/bin/env bash
# usage: probe.sh <probe test binary>; server is the docker container "db"
BIN=$1
if [[ $SERVER == mariadb* ]]; then CLI=mariadb; DUMP=mariadb-dump; else CLI=mysql; DUMP=mysqldump; fi
q()  { docker exec -i db $CLI -uroot -ppassword --default-character-set=utf8mb4 "$@" 2> >(grep -v 'on the command line' >&2); }
dmp(){ docker exec db $DUMP -uroot -ppassword "$@" 2> >(grep -v 'on the command line' >&2); }
tab(){ PROBE_FILE=$1 PROBE_DB=$2 $BIN probe --exact --ignored --nocapture 2>&1 | grep -a -A4 '^PROBE\|panicked' | grep -av '^$\|^test \|running' ; }
fresh(){ q -e "DROP DATABASE IF EXISTS $1; CREATE DATABASE $1"; }
norm(){ dmp --routines --events --triggers --hex-blob --skip-dump-date --skip-comments $1; }
oracle(){ # name file
  echo; echo "=================== CASE $1"
  fresh a; fresh b
  tab $2 a | cut -c1-500
  if q b < $2 > /tmp/cli.log 2>&1; then echo "CLIENT: OK"; else echo "CLIENT: ERR $(head -c 400 /tmp/cli.log)"; fi
  norm a > /tmp/a.sql; norm b > /tmp/b.sql
  if diff /tmp/a.sql /tmp/b.sql > /tmp/d.txt; then echo "COMPARE: SAME ($(wc -l < /tmp/a.sql) lines)"; else echo "COMPARE: DIFFERENT"; head -30 /tmp/d.txt | cut -c1-200; fi
}
q -e 'SELECT VERSION()'
q -e 'SET GLOBAL log_bin_trust_function_creators=1' || true


echo; echo "=================== CASE sqlmode"
printf "DELIMITER //\nCREATE PROCEDURE p(IN n INT)\nBEGIN\n  IF n = 1 || n = 2 THEN SELECT 'yes' AS r; ELSE SELECT 'no' AS r; END IF;\nEND//\nDELIMITER ;\n" > pipes.sql
printf "CREATE VIEW v AS SELECT 1 || 0 AS r;\n" > view.sql
for f in pipes view; do
  fresh a; fresh b
  tab $f.sql a | cut -c1-200; q b < $f.sql && echo "CLIENT: OK $f"
  for db in a b; do
    if [[ $f == pipes ]]; then echo "$f db=$db CALL p(1) -> $(q -N $db -e 'CALL p(1)' 2>&1)"; else echo "$f db=$db SELECT v -> $(q -N $db -e 'SELECT r FROM v' 2>&1)"; fi
  done
  q -N -e "SELECT ROUTINE_SCHEMA, SQL_MODE FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA IN ('a','b')"
done

echo; echo "=================== CASE databases with the client"
fresh shop; q shop -e "CREATE TABLE cat (id int primary key)"
dmp --databases shop > dbs.sql
q shop -e "INSERT INTO cat VALUES (99)"; fresh other
q other < dbs.sql && echo "CLIENT: OK"
echo "client: tables in other $(q -N -e "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema='other'"), row 99 $(q -N -e 'SELECT COUNT(*) FROM shop.cat WHERE id=99')"
