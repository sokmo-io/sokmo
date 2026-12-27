CREATE USER IF NOT EXISTS 'shop'@'127.0.0.1' IDENTIFIED WITH caching_sha2_password BY 'Secret1' REQUIRE NONE ACCOUNT LOCK COMMENT 'sokmo:0193f2a1-7c4d';
CREATE USER IF NOT EXISTS 'shop'@'localhost' IDENTIFIED WITH auth_socket AS 'root' ACCOUNT LOCK COMMENT 'sokmo:0193f2a1-7c4d';
CREATE DATABASE IF NOT EXISTS `shop` CHARACTER SET utf8mb4;
GRANT ALL ON `shop`.* TO 'shop'@'127.0.0.1';
GRANT SELECT, SHOW VIEW ON `shop`.* TO 'shop'@'localhost';
ALTER USER 'shop'@'localhost' ACCOUNT UNLOCK;
ALTER USER 'shop'@'127.0.0.1' IDENTIFIED WITH caching_sha2_password BY 'Secret1' REQUIRE NONE WITH MAX_USER_CONNECTIONS 31 ACCOUNT UNLOCK;
SELECT 'database', '', '' FROM information_schema.schemata WHERE schema_name = 'shop'
UNION ALL
SELECT 'account', host, COALESCE(JSON_UNQUOTE(JSON_EXTRACT(user_attributes, '$.metadata.comment')), '')
    FROM mysql.user WHERE user = 'shop';
SET SESSION information_schema_stats_expiry = 0;
SELECT schema_name, (SELECT CAST(COALESCE(SUM(data_length + index_length), 0) AS UNSIGNED)
    FROM information_schema.tables t WHERE t.table_schema = s.schema_name)
    FROM information_schema.schemata s WHERE schema_name IN ('shop');
SET SESSION information_schema_stats_expiry = 0;
SET SESSION max_execution_time = 10000;
SELECT JSON_OBJECT(
    'version', CAST(SUBSTRING_INDEX(VERSION(), '.', 1) AS UNSIGNED),
    'release', SUBSTRING_INDEX(VERSION(), '.', 2),
    'bytes', CAST(COALESCE(SUM(data_length + index_length), 0) AS UNSIGNED),
    'connections', (SELECT COUNT(*) FROM information_schema.processlist
        WHERE user = 'shop' AND command <> 'Sleep'),
    'tables', COUNT(*)) FROM information_schema.tables WHERE table_schema = 'shop' AND table_type = 'BASE TABLE';
SELECT JSON_OBJECT('name', table_name, 'bytes', CAST(COALESCE(data_length + index_length, 0) AS UNSIGNED))
    FROM information_schema.tables WHERE table_schema = 'shop' AND table_type = 'BASE TABLE' ORDER BY COALESCE(data_length + index_length, 0) DESC, table_name LIMIT 5;
SET SESSION time_zone = '+00:00';
SET SESSION max_execution_time = 10000;
START TRANSACTION WITH CONSISTENT SNAPSHOT, READ ONLY;
SELECT JSON_OBJECT('queue', queue, 'pending', COUNT(*) - COUNT(reserved_at), 'reserved', COUNT(reserved_at),
    'oldest_seconds', GREATEST(0, UNIX_TIMESTAMP() - MIN(IF(reserved_at IS NULL, created_at, NULL)))) FROM `shop`.`jobs` GROUP BY queue;
SELECT JSON_OBJECT('queue', queue, 'failed', COUNT(*)) FROM `shop`.`failed_jobs` GROUP BY queue;
SELECT JSON_OBJECT('job_id', CAST(id AS CHAR), 'connection', NULL, 'queue', queue,
    'failed_at', DATE_FORMAT(failed_at, '%Y-%m-%dT%H:%i:%s+00:00'), 'error', LEFT(error, 8192),
    'name', LEFT(COALESCE(CASE WHEN OCTET_LENGTH(payload) <= 1048576 AND JSON_VALID(payload) THEN COALESCE(
        IF(JSON_TYPE(JSON_EXTRACT(payload, '$.displayName')) = 'STRING', JSON_UNQUOTE(JSON_EXTRACT(payload, '$.displayName')), NULL),
        IF(JSON_TYPE(JSON_EXTRACT(payload, '$.display_name')) = 'STRING', JSON_UNQUOTE(JSON_EXTRACT(payload, '$.display_name')), NULL),
        IF(JSON_TYPE(JSON_EXTRACT(payload, '$.job')) = 'STRING', JSON_UNQUOTE(JSON_EXTRACT(payload, '$.job')), NULL)) END, 'Unknown job'), 512))
    FROM `shop`.`failed_jobs` ORDER BY failed_at DESC, id DESC LIMIT 50;
SELECT JSON_OBJECT('origin', JSON_OBJECT('connection', MIN(NULL), 'queue', MIN(queue)))
    FROM `shop`.`failed_jobs` GROUP BY CAST(NULL AS BINARY), CAST(queue AS BINARY) LIMIT 51;
COMMIT;
