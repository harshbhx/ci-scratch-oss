for img in mysql:8.4 mariadb:11.4; do
  echo "################ $img"; c=mysql; [[ $img == mariadb* ]] && c=mariadb
  docker run -d --name db -e MYSQL_ROOT_PASSWORD=pw -e MARIADB_ROOT_PASSWORD=pw $img >/dev/null
  for _ in $(seq 60); do docker exec db $c -h127.0.0.1 -uroot -ppw -e 'select 1' >/dev/null 2>&1 && break; sleep 2; done
  docker exec -i db $c -uroot -ppw -t <<'S'
CREATE DATABASE d; USE d; CREATE TABLE t(a INT);
CREATE TRIGGER second BEFORE INSERT ON t FOR EACH ROW SET NEW.a=NEW.a;
CREATE TRIGGER first BEFORE INSERT ON t FOR EACH ROW PRECEDES second SET NEW.a=NEW.a;
SHOW CREATE TRIGGER first\G
S
  docker rm -f db >/dev/null
done
