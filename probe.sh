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

fresh shop
q shop <<'SQL'
CREATE TABLE cat (id int primary key, name varchar(50)) ENGINE=InnoDB;
CREATE TABLE products (id int primary key auto_increment, cat_id int, stock int not null, previous int, note text, meta json,
  twice int GENERATED ALWAYS AS (stock*2) STORED, KEY(cat_id), FOREIGN KEY (cat_id) REFERENCES cat(id));
CREATE TABLE stock_log (id int, note varchar(100));
CREATE TABLE parts (id int not null, y int not null, primary key(id,y)) PARTITION BY RANGE (y) (PARTITION p0 VALUES LESS THAN (2020), PARTITION p1 VALUES LESS THAN MAXVALUE);
INSERT INTO cat VALUES (1,'a;b'),(2,'DELIMITER ;;');
INSERT INTO products (cat_id,stock,note,meta) VALUES (1,5,'line one;\n\n-- not a comment;\n/* nor this; */\n# or this;\nDELIMITER //\nit''s \\ here','{"k":"v;"}'),(2,7,'héllo 🚀;',NULL);
INSERT INTO parts VALUES (1,2010),(2,2030);
CREATE VIEW v AS SELECT p.id, c.name FROM products p JOIN cat c ON c.id=p.cat_id;
DELIMITER $$
CREATE TRIGGER t1 BEFORE UPDATE ON products FOR EACH ROW BEGIN
  -- keep the last value; it's shown
  /* and; this */
  # and this;
  IF NEW.stock <> OLD.stock THEN SET NEW.previous = OLD.stock; END IF;
END$$
CREATE TRIGGER t2 AFTER INSERT ON products FOR EACH ROW INSERT INTO stock_log VALUES (NEW.id, 'new;;')$$
CREATE PROCEDURE restock(IN pid INT, IN n INT) COMMENT 'it''s;' BEGIN
  -- called by the shop
  UPDATE products SET stock = stock + n WHERE id = pid;
  SELECT ';;', "//", `id` FROM cat;
END$$
CREATE FUNCTION dbl(n int) RETURNS int DETERMINISTIC BEGIN RETURN n*2; END$$
CREATE EVENT ev ON SCHEDULE AT '2035-01-01 00:00:00' ON COMPLETION PRESERVE DISABLE DO BEGIN DELETE FROM stock_log; END$$
DELIMITER ;
SQL
q shop -e "CREATE TABLE big (id int auto_increment primary key, s varchar(200)); INSERT INTO big (s) VALUES (REPEAT('x;',100));"
for i in $(seq 1 15); do q shop -e "INSERT INTO big (s) SELECT s FROM big"; done
[[ $SERVER == mariadb* ]] && q shop -e "CREATE SEQUENCE seq1 START WITH 10; SELECT NEXTVAL(seq1)"

dmp shop > default.sql;                                  oracle dump-default default.sql
dmp --routines --events --triggers shop > full.sql;      oracle dump-routines-events full.sql
dmp --routines --events --compact shop > compact.sql;    oracle dump-compact compact.sql
dmp --routines --skip-extended-insert --add-drop-trigger --single-transaction shop --ignore-table=shop.big > ske.sql; oracle dump-skip-extended ske.sql
gzip -kf full.sql;                                       echo; echo "=================== CASE gzip"; fresh a; tab full.sql.gz a | cut -c1-300

echo; echo "=================== CASE backslash-mode routine"
fresh nbe
q nbe <<'SQL'
SET sql_mode='NO_BACKSLASH_ESCAPES';
CREATE TABLE t (id int);
DELIMITER ;;
CREATE PROCEDURE p() BEGIN SELECT 'C:\'; END;;
DELIMITER ;
SQL
dmp --routines nbe > nbe.sql; oracle dump-no-backslash-escapes nbe.sql

fresh bin
q bin -e "CREATE TABLE files (id binary(16) primary key, data blob); INSERT INTO files VALUES (UNHEX('F0E1D2C3B4A5968778695A4B3C2D1E0F'), UNHEX('89504E470D0A1A0AFFFE'))"
dmp bin > bin.sql; oracle dump-binary-default bin.sql
dmp --hex-blob bin > binhex.sql; oracle dump-binary-hexblob binhex.sql
echo; echo "=================== CASE binary dump over an existing table"
tab bin.sql bin | cut -c1-300; q bin -e "SELECT COUNT(*) AS rows_left FROM files"

echo; echo "=================== CASE --databases dump imported with another database selected"
for opt in "--databases" "--databases --add-drop-database"; do
  dmp --routines $opt shop --ignore-table=shop.big > dbs.sql
  echo "--- dump options: $opt"; grep -m3 -n '^USE\|^CREATE DATABASE\|DROP DATABASE' dbs.sql | cut -c1-150
  q shop -e "INSERT INTO cat VALUES (99,'added after the dump'); CREATE TABLE IF NOT EXISTS later (id int); INSERT INTO later VALUES (1)"
  fresh other
  tab dbs.sql other | cut -c1-400
  echo "tables in other (the selected database): $(q -N -e "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema='other'")"
  echo "row 99 still in shop.cat: $(q -N -e "SELECT COUNT(*) FROM shop.cat WHERE id=99")"
  echo "shop.later exists: $(q -N -e "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema='shop' AND table_name='later'")"
done

printf 'CREATE TABLE t (id int);\nDELIMITER $$\nCREATE PROCEDURE p()\nBEGIN\n  SELECT 1;\nEND$$\nDELIMITER ;\nINSERT INTO t VALUES (1);\n' > dollar.sql; oracle hand-dollar dollar.sql
sed 's/$/\r/' dollar.sql > crlf.sql; oracle hand-crlf crlf.sql
printf 'DELIMITER ;;\nCREATE PROCEDURE p()\nBEGIN\n  SELECT 1;\nEND\n' > nofinal.sql; oracle hand-missing-final-delimiter nofinal.sql
printf 'DELIMITER //\n/*!50003 CREATE PROCEDURE p() SELECT 1 *///\nDELIMITER ;\n' > execslash.sql; oracle hand-exec-comment-then-slashes execslash.sql
printf 'CREATE TABLE t (id int primary key);\nINSERT INTO t VALUES (1); INSERT INTO t VALUES (1);\n' > two.sql; oracle hand-two-on-a-line-second-fails two.sql
printf 'CREATE TABLE t (id int primary key);\nINSERT INTO t VALUES (1); SELECT 1; SELECT nope;\nINSERT INTO t VALUES (2);\n' > three.sql; oracle hand-third-result-fails three.sql

echo; echo "=================== CASE cancel during a slow statement inside LOCK TABLES"
fresh c; q c -e "CREATE TABLE t (id int)"
printf 'LOCK TABLES t WRITE;\nINSERT INTO t SELECT SLEEP(20);\nUNLOCK TABLES;\n' > cancel.sql
PROBE_CANCEL_MS=4000 tab cancel.sql c
