set -e
export MYSQL_PWD=root
m() { mysql -h127.0.0.1 -uroot t --comments "$@"; }
m -e "CREATE TABLE users(id INT PRIMARY KEY); CREATE TABLE orders(id INT PRIMARY KEY, user_id INT, status VARCHAR(9), FOREIGN KEY(user_id) REFERENCES users(id)); INSERT INTO users VALUES(1); INSERT INTO orders VALUES(10,1,'open');"
printf '%s\n' "# it's a note" "SELECT o.user_id FROM orders o WHERE o.status = 'open';" > /tmp/q.sql
m --column-type-info < /tmp/q.sql
