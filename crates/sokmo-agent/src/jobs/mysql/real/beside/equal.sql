-- What a copy could get wrong. Each table has at least one row.
CREATE TABLE tree (id INT PRIMARY KEY, parent INT, FOREIGN KEY (parent) REFERENCES tree (id) ON DELETE CASCADE);
INSERT INTO tree VALUES (1, NULL), (2, 1), (3, 2);
CREATE TABLE ring_a (id INT PRIMARY KEY, b INT);
CREATE TABLE ring_b (id INT PRIMARY KEY, a INT, FOREIGN KEY (a) REFERENCES ring_a (id) ON UPDATE CASCADE);
ALTER TABLE ring_a ADD FOREIGN KEY (b) REFERENCES ring_b (id) ON DELETE SET NULL;
INSERT INTO ring_a VALUES (1, NULL);
INSERT INTO ring_b VALUES (1, 1);
UPDATE ring_a SET b = 1;
CREATE TABLE full_names (first VARCHAR(20), last VARCHAR(20), n INT,
    whole VARCHAR(41) AS (CONCAT(first, ' ', last)) VIRTUAL, square INT AS (n * n) STORED, UNIQUE KEY (square));
INSERT INTO full_names (first, last, n) VALUES ('Zoë', '京都', 7), (NULL, '', -8);
CREATE TABLE letters (id INT PRIMARY KEY, western VARCHAR(20) CHARACTER SET latin1, japanese VARCHAR(20) CHARACTER SET sjis,
    wide VARCHAR(20) CHARACTER SET utf16, short VARCHAR(20) CHARACTER SET utf8mb3, exact VARCHAR(20) COLLATE utf8mb4_bin,
    raw VARBINARY(300)) DEFAULT CHARACTER SET latin1;
INSERT INTO letters VALUES (1, _latin1 x'8081E9FF', _sjis x'835C8140', _utf16 x'D83CDF81', '京', 'a ', x'000A0D1A22275C7FC3A9FF'),
    (2, '', NULL, 'NULL', '\\N', '\'', '');
CREATE TABLE without_key (a INT, b TEXT);
INSERT INTO without_key VALUES (2, 'twice'), (1, NULL), (2, 'twice'), (NULL, '');
CREATE TABLE `-- odd;; "京" \\ %s
CREATE TABLE ``x` (`a b``c` INT PRIMARY KEY COMMENT 'DELIMITER ;;', `select` INT, KEY `a key` (`select` DESC));
INSERT INTO `-- odd;; "京" \\ %s
CREATE TABLE ``x` VALUES (0, 1), (-1, NULL);
CREATE TABLE kinds (id BIGINT UNSIGNED PRIMARY KEY AUTO_INCREMENT, big DECIMAL(65,30), d DOUBLE, t TIMESTAMP(6) NULL,
    at DATETIME(3), y YEAR, clock TIME(2), bits BIT(9), e ENUM('a', '', 'ü'), s SET('x', 'y'), place POINT, j JSON,
    hidden INT INVISIBLE DEFAULT 5, CHECK (y > 1999)) AUTO_INCREMENT = 77;
SET SESSION time_zone = '+00:00';
INSERT INTO kinds (big, d, t, at, y, clock, bits, e, s, place, j, hidden) VALUES
    (-12345678901234567890.123456789012345678901234567890, 1e300 / 3, '2026-03-29 01:30:00.123456', '1000-01-01 00:00:00.001',
        2026, '-838:59:59', b'100000001', 'ü', 'x,y', ST_GeomFromText('POINT(1 2)'), '{"a": [1, 2.50, "\\n🎁"]}', 6),
    (0, 0.1, '2026-10-25 01:30:00', NULL, NULL, NULL, NULL, '', '', NULL, 'null', NULL);
CREATE TABLE zero (id INT PRIMARY KEY AUTO_INCREMENT, day DATE);
SET SESSION sql_mode = 'NO_AUTO_VALUE_ON_ZERO';
INSERT INTO zero VALUES (0, '0000-00-00'), (5, NULL);
SET SESSION sql_mode = DEFAULT;
CREATE TABLE parted (id INT, made DATE, PRIMARY KEY (id, made)) PARTITION BY RANGE (YEAR(made))
    (PARTITION old VALUES LESS THAN (2026), PARTITION new VALUES LESS THAN MAXVALUE);
INSERT INTO parted VALUES (1, '2025-12-31'), (1, '2026-01-01');
CREATE TABLE words (id INT PRIMARY KEY, body MEDIUMTEXT, FULLTEXT KEY (body)) COMMENT = 'it''s; fine';
INSERT INTO words VALUES (1, REPEAT('long row 京 ', 200000));
