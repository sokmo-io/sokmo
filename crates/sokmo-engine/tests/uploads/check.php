<?php

/*
 * php check.php <file of a site> <its log>
 *
 * Fills $_FILES as PHP does and calls the library, and then the file that the engine wrote for a site. It makes its
 * examples itself: a few bytes that begin like a picture. The only code in them is the marker `<?php echo 1;`.
 */

$check = require __DIR__ . '/../../src/uploads/uploads.php';
[, $site_file, $site_log] = $argv;
$dir = sys_get_temp_dir() . '/sokmo-uploads-' . getmypid();
mkdir($dir);
$log = "$dir/uploads.log";
$failed = $count = 0;
$is = static function (string $what, mixed $got, mixed $want) use (&$failed, &$count): void {
    $count++;
    if ($got !== $want) {
        $failed++;
        echo "FAILED $what\n  got  ", json_encode($got), "\n  want ", json_encode($want), "\n";
    }
};
$marker = '<?php echo 1;';
$made = 0;
$one = static function (string $name, string $bytes) use ($dir, &$made): array {
    $temp = "$dir/" . $made++;
    file_put_contents($temp, $bytes);

    return ['name' => $name, 'full_path' => $name, 'type' => 'image/jpeg', 'tmp_name' => $temp, 'error' => 0, 'size' => strlen($bytes)];
};
$read = static function (string $log): array {
    $lines = is_file($log) ? file($log, FILE_IGNORE_NEW_LINES) : [];
    file_put_contents($log, '');

    return array_map(static fn (string $line): array => json_decode($line, true, 9, JSON_THROW_ON_ERROR), $lines);
};
$sums = static fn (array $lines): array => [
    array_sum(array_column($lines, 'files')),
    array_sum(array_column($lines, 'refused')),
];
$_SERVER['REQUEST_URI'] = '/photos?token=secret';
$_SERVER['REMOTE_ADDR'] = '203.0.113.24';

// The middle of every picture: text that a strict search would find, and nothing that is code.
$middle = str_repeat("\x01<?=\x9A\x02<?php\x81\xFF a photo of 1 < 2 <?xml ?> ", 40);
$pictures = array_map(static fn (string $start): string => $start . $middle, [
    'jpg' => "\xFF\xD8\xFF\xE0", 'png' => "\x89PNG\r\n\x1A\n", 'gif' => 'GIF89a', 'webp' => "RIFF\1\2\3\4WEBPVP8 ",
    'avif' => "\0\0\0\x20ftypavif", 'heic' => "\0\0\0\x18ftypheic", 'jxl' => "\xFF\x0A", 'jp2' => "\0\0\0\x0CjP  \r\n",
    'tiff' => "II*\0", 'ico' => "\0\0\1\0\1\0", 'bmp' => 'BM' . str_repeat("\0", 12) . pack('V', 40),
]);
$jpg = $pictures['jpg'];

// Name, bytes, and what must come out.
$examples = [];
foreach ($pictures as $format => $bytes) {
    $examples[] = ["photo.$format", $bytes, null];
    $examples[] = ["photo.$format", "$bytes$marker\n", 'code-in-picture'];
}
foreach (['jpg', 'jpeg', 'png', 'gif', 'webp', 'avif', 'bmp', 'ico', 'heic'] as $format) {
    $examples[] = ["photo.$format", "$marker\n", 'no-picture'];
}
foreach (['a.php', 'A.PHP', 'a.php7', 'a.phtml', 'a.pht', 'a.phar', 'a.phps', 'a.php.', 'a.php ', 'a.php. .', ' a.php'] as $name) {
    $examples[] = [$name, "$marker\n", 'script-name'];
}
foreach (['.htaccess', '.user.ini', '.HTACCESS', '.htaccess.', ' .user.ini', '.htpasswd'] as $name) {
    $examples[] = [$name, "# example\n", 'server-settings'];
}
array_push(
    $examples,
    ['IMG_0001.JPG', $pictures['heic'], null],
    ['photo.jpg', $pictures['png'], null],
    ['blob', $pictures['png'], null],
    ['blob', $pictures['png'] . $marker, 'code-in-picture'],
    ['empty.jpg', '', null],
    ['dark.bmp', $pictures['bmp'] . str_repeat('<?=', 4000), null],
    ['page.png', "<!doctype html><title>Not found</title>\n", 'no-picture'],
    ['text.bmp', 'BM is how this text begins, but it is text.', 'no-picture'],
    ['echo.gif', $pictures['gif'] . '<?= "hello, this is text" ?>', 'code-in-picture'],
    ['my-php.jpg', $jpg, null],
    ['learn.php-basics.pdf', "%PDF-1.4\n($marker) Tj\n%%EOF\n", null],
    ['notes.txt', "How to write PHP: $marker\n", null],
    ['code.zip', "PK\3\4$marker", null],
    ['a.php.jpg', $jpg, 'script-inside-name', 'note'],
    ['a.php.jpg', 'just text', 'no-picture'],
    ['logo.svg', '<svg xmlns="http://www.w3.org/2000/svg"/>', 'opens-with-scripts', 'note'],
    ['PAGE.HTML', '<!doctype html><title>Example</title>', 'opens-with-scripts', 'note'],
    ['feed.xml', '<feed/>', 'opens-with-scripts', 'note'],
);
// Over the border of two pieces.
foreach ([1, 3, 6] as $shift) {
    $examples[] = ["border-$shift.jpg", str_pad($jpg, 262144 - $shift, "\0") . $marker, 'code-in-picture'];
}
foreach ($examples as $example) {
    [$name, $bytes, $reason] = $example;
    $does = $example[3] ?? ($reason === null ? null : 'refuse');
    $refuse = $does === 'refuse';
    $what = "$name, " . strlen($bytes) . ' bytes, ' . ($reason ?? 'fine');
    $_FILES = $before = ['photo' => $one($name, $bytes)];
    $check(['mode' => 'watch', 'log' => $log]);
    $is("watch changes nothing: $what", $_FILES, $before);
    $lines = $read($log);
    $is("watch: $what", [$lines[0]['does'], $lines[0]['reason'] ?? null], [$refuse ? 'would-refuse' : $does ?? 'passed', $reason]);
    $is("watch counts every file: $what", $sums($lines), [1, 0]);
    $check(['mode' => 'on', 'log' => $log]);
    $is("on: $what", [$_FILES['photo']['error'], $_FILES['photo']['tmp_name'] === ''], $refuse ? [UPLOAD_ERR_EXTENSION, true] : [0, false]);
    $is("on counts it once: $what", $sums($read($log)), $refuse ? [0, 1] : [1, 0]);
}

// A tree of files: only the bad one changes, and the fields keep their shape.
$good = $one('x.png', $pictures['png'])['tmp_name'];
$tree = [];
foreach (['name' => ['x.png', 'x.php', 'y.png'], 'full_path' => ['x.png', 'x.php', 'y.png'], 'type' => ['t', 't', 't'],
    'tmp_name' => [$good, $good, $good], 'error' => [0, 0, 0], 'size' => [9, 9, 9]] as $key => [$a, $b, $c]) {
    $tree[$key] = ['a' => [$a, $b], 'b' => ['c' => ['d' => $c]]];
}
$_FILES = ['team' => $tree];
$check(['mode' => 'on', 'log' => $log]);
[$tree['type']['a'][1], $tree['tmp_name']['a'][1], $tree['error']['a'][1], $tree['size']['a'][1]] = ['', '', 8, 0];
$is('nested fields', $_FILES['team'], $tree);
$read($log);

// The line: no name, no query, no unknown ending, no long random part. The address only when it was asked for.
$_SERVER['REQUEST_URI'] = '/reset/4f9a8b7c6d5e4f3a2b1c0d9e8f/photo?email=someone';
foreach ([[false, 'jane.doe.php', []], [true, 'jane.doe.php', ['address' => '203.0.113.24']], [true, 'jane.php.doe', []]] as [$address, $name, $more]) {
    $_FILES = ['f' => $one($name, '12345')];
    $check(['mode' => 'on', 'log' => $log, 'address' => $address]);
    $line = $read($log)[0];
    unset($line['time']);
    $refused = str_ends_with($name, '.php');
    $is("line of $name", $line, ['does' => $refused ? 'refuse' : 'note', 'reason' => $refused ? 'script-name' : 'script-inside-name',
        'path' => '/reset/*/photo', 'ext' => $refused ? 'php' : 'other', 'size' => 5] + $more);
}

// An allowed page takes scripts, and never a file that changes how a server works.
foreach (['/import/x' => 0, '/photos' => 0, '/photos/x' => 8, '/import/../a' => 8, '/import/%2e%2e/a' => 8, '/importer' => 8] as $path => $error) {
    $_SERVER['REQUEST_URI'] = $path;
    $_FILES = ['f' => $one('a.php', $marker), 'g' => $one('.htaccess', '#')];
    $check(['mode' => 'on', 'log' => $log, 'allow' => ['/photos', '/import/*']]);
    $is("allow $path", [$_FILES['f']['error'], $_FILES['g']['error']], [$error, 8]);
    $is("allow $path, sums", $sums($read($log)), $error ? [0, 2] : [1, 1]);
}
// The panel and its page read the same examples.
foreach (json_decode(file_get_contents(__DIR__ . '/allowed-pages.json'), true) as ['allowed' => $allow, 'page' => $page, 'covers' => $covers]) {
    $_SERVER['REQUEST_URI'] = $page;
    $_FILES = ['f' => $one('a.php', $marker)];
    $check(['mode' => 'on', 'log' => $log, 'allow' => [$allow]]);
    $is("$allow for $page", $_FILES['f']['error'], $covers ? 0 : 8);
    $read($log);
}
$_SERVER['REQUEST_URI'] = '/photos';

// It never breaks a request: a file that is gone, no folder for the log, bad settings, shapes that PHP does not make.
ob_start();
$gone = ['tmp_name' => "$dir/gone"] + $one('a.jpg', $jpg);
$_FILES = ['f' => $gone, 'g' => $one('a.php', '')];
$check(['mode' => 'on', 'log' => $log]);
$is('a file that cannot be read passes, and the next one is checked', [$_FILES['f'], $_FILES['g']['error']], [$gone, 8]);
$lines = $read($log);
$is('one line says so', [$lines[0]['does'], $lines[0]['reason'], $sums($lines)], ['error', 'passed-unchecked', [1, 1]]);
$_FILES = ['f' => $one('a.php', '')];
$check(['mode' => 'on', 'log' => '/no/such/folder/uploads.log']);
$is('no folder for the log', $_FILES['f']['error'], 8);
foreach ([['allow' => 'text'], ['off' => null], ['seconds' => 'x'], ['file_bytes' => []]] as $bad) {
    $_FILES = ['f' => $one('a.jpg', $jpg)];
    $check($bad + ['mode' => 'on', 'log' => $log]);
    $is('bad settings ' . json_encode($bad), $_FILES['f']['error'], 0);
}
foreach (['text', null, ['name' => 'a.php'], ['name' => ['x' => 'a.php'], 'error' => ['x' => 0]]] as $odd) {
    $_FILES = ['f' => $odd, 'g' => $one('a.php', '')];
    $check(['mode' => 'on', 'log' => $log]);
    $is('odd shape ' . json_encode($odd), [$_FILES['f'], $_FILES['g']['error']], [$odd, 8]);
}
$is('nothing is printed', ob_get_clean(), '');
$is('no error is left for the app', error_get_last(), null);
$read($log);

// The log has a limit, and so has one request.
$_FILES = array_fill(0, 50, $one('a.php', ''));
$check(['mode' => 'on', 'log' => $log]);
$lines = $read($log);
unset($lines[20]['time']);
$is('20 lines, and one with the sums', [count($lines), $lines[20]], [21, ['does' => 'passed', 'refused' => 50]]);
$is('all of them are refused', array_unique(array_column($_FILES, 'error')), [8]);
$_FILES = [...array_fill(0, 45, $one('a.php', '')), ...array_fill(0, 5, $one('a.svg', '<svg/>'))];
$check(['mode' => 'watch', 'log' => $log]);
$lines = $read($log);
unset($lines[20]['time']);
$is('watch: the sums of 50 files', $lines[20], ['does' => 'passed', 'files' => 50, 'would_refuse' => 45, 'scripts' => 5]);
// Somebody keeps the lock for ever.
$held = fopen($log, 'rb');
flock($held, LOCK_EX);
$_FILES = ['f' => $one('a.php', '')];
$start = hrtime(true);
$check(['mode' => 'on', 'log' => $log]);
$is('a held lock stops nobody', [(hrtime(true) - $start) / 1e6 < 200, $_FILES['f']['error']], [true, 8]);
fclose($held);
$is('and the lines are there', count($read($log)), 2);
for ($i = 0; $i < 60; $i++) {
    $_FILES = ['f' => $one('a.png', $pictures['png'])];
    $check(['mode' => 'on', 'log' => $log, 'log_bytes' => 1000]);
}
clearstatcache();
$is('a full log stops', filesize($log) < 1200, true);
$is('and its last line says so', array_column(array_slice($read($log), -1), 'reason'), ['log-full']);
symlink($good, "$dir/link");
$_FILES = ['f' => $one('a.php', '')];
$check(['mode' => 'on', 'log' => "$dir/link"]);
$is('it never writes through a link', file_get_contents($good), $pictures['png']);

// A file that is too large to read in the time and the memory of a request: its start and its last piece.
$long = str_pad($jpg, 3 << 20, "\0");
foreach ([['', 0, 'read-in-part'], [$marker, 8, 'code-in-picture']] as [$end, $error, $reason]) {
    $_FILES = ['f' => $one('a.jpg', $long . $end)];
    $check(['mode' => 'on', 'log' => $log, 'file_bytes' => 1 << 20]);
    $is("large, $reason", [$_FILES['f']['error'], $read($log)[0]['reason']], [$error, $reason]);
}

// The file of a site, with the settings that the engine gave it. It leaves no name behind.
$names = static fn (): array => [get_defined_functions()['user'], get_declared_classes(), array_keys($GLOBALS)];
$_SERVER['REQUEST_URI'] = '/profile/photo';
$_FILES = ['f' => $one('a.php', $marker), 'g' => $one('a.png', $pictures['png'])];
$lines = $site_error = $site_lines = null;
$before = $names();
require $site_file;
$is('the file of a site leaves no name', $names(), $before);
$is('the file of a site refuses', [$_FILES['f']['error'], $_FILES['g']['error']], [8, 0]);
$lines = $read($site_log);
$is('the file of a site writes its log', [$lines[0]['reason'], $lines[0]['address'], $sums($lines)], ['script-name', '203.0.113.24', [1, 1]]);
$_SERVER['REQUEST_URI'] = '/import/x';
$_FILES = ['f' => $one('a.php', $marker)];
require $site_file;
$is('the file of a site knows an allowed page', $_FILES['f']['error'], 0);

array_map(unlink(...), glob("$dir/*"));
rmdir($dir);
echo PHP_VERSION, ': ', $count - $failed, " of $count checks passed\n";
exit($failed ? 1 : 0);
