#!/bin/bash
# usage: plans.sh <label> <port>
set -e
q() { mysql -h127.0.0.1 -P"$2" -uroot -proot t -N -r -e "$1" 2>/dev/null; }
q "CREATE TABLE IF NOT EXISTS users(id INT PRIMARY KEY, city INT, name VARCHAR(50)); CREATE TABLE IF NOT EXISTS admins(id INT PRIMARY KEY, name VARCHAR(50)); CREATE TABLE IF NOT EXISTS orders(id INT PRIMARY KEY, user_id INT, total INT);
INSERT IGNORE INTO users VALUES(1,1,'a'),(2,1,'b'),(3,2,'c'); INSERT IGNORE INTO admins VALUES(1,'a'),(2,'b'); INSERT IGNORE INTO orders VALUES(1,1,5),(2,1,6),(3,2,7);" "$2"
mkdir -p /tmp/plans
s() { q "EXPLAIN FORMAT=JSON $2" "$PORT" > "/tmp/plans/$LABEL-$1.json"; }
LABEL=$1; PORT=$2
q "SELECT VERSION()" "$PORT"
s 0-control-join "SELECT * FROM users u JOIN orders o ON o.user_id = u.id"
s 1-union "SELECT name FROM users UNION SELECT name FROM admins"
s 2-union-all "SELECT name FROM users UNION ALL SELECT name FROM admins"
s 3-derived "SELECT * FROM (SELECT user_id, SUM(total) s FROM orders GROUP BY user_id) x WHERE s > 5"
s 4-where-subquery "SELECT * FROM users u WHERE u.id > (SELECT MAX(o.total) - 100 FROM orders o WHERE o.user_id = u.city)"
s 5-select-subquery "SELECT u.name, (SELECT COUNT(*) FROM orders o WHERE o.user_id = u.id) c FROM users u"
s 6-window "SELECT name, ROW_NUMBER() OVER (ORDER BY city) r FROM users"
s 7-order "SELECT * FROM users ORDER BY name"
