<?php

/*
 * Sokmo: looks at uploaded files before the app sees them. PHP 8.3 to 8.6, no dependencies.
 *
 * This file only returns a function, so it leaves no name behind. The engine writes the file of a site from it,
 * which calls the function with the settings of that site. PHP loads that file with auto_prepend_file.
 *
 * A refused file becomes a failed upload (UPLOAD_ERR_EXTENSION), so the app shows its own error.
 * An uploaded file is only read as bytes: it is never run, included or given to another program.
 * If anything here fails, the file passes and one line in the log says so. A log that cannot be written
 * changes nothing: a bad file is still refused.
 *
 * To add a rule, add one entry to $rules. The agent has to know its reason too: see docs/protection.md.
 */

return static function (array $settings = []): void {
    // Most requests have no files and end here.
    if (empty($_FILES)) {
        return;
    }

    $settings += [
        'mode' => 'watch',            // watch: only report. on: refuse. Anything else: do nothing.
        'log' => null,                // JSON lines. Null: PHP's own error log.
        'address' => false,           // Whether the line of a refused file has the address of the visitor.
        'log_bytes' => 262144,        // About the largest size of the log. Not for PHP's own error log.
        'off' => [],                  // Reasons that are not used on this site, such as 'script-inside-name'.
        'allow' => [],                // Paths where only files like .htaccess are refused: '/import', or '/import/*'.
        'file_bytes' => 67108864,     // The most to read of one file: its start and its last piece.
        'request_bytes' => 268435456, // The most to read for one request.
        'seconds' => 1.0,             // The most time for one request.
    ];
    $on = $settings['mode'] === 'on';
    if (!$on && $settings['mode'] !== 'watch') {
        return;
    }

    // The lines of one request are written together, at the end: at most 20, and one with the sums of all files.
    $lines = [];
    $passed = 0;
    $sums = ['refused' => 0, 'would_refuse' => 0, 'scripts' => 0, 'unchecked' => 0];
    $report = static function (string $does, string $reason, array $more) use ($settings, &$lines, &$sums): void {
        $sum = match (true) {
            $does === 'refuse' => 'refused',
            $does === 'would-refuse' => 'would_refuse',
            $reason === 'opens-with-scripts' => 'scripts',
            $does === 'error' && isset($more['ext']) => 'unchecked',
            default => null,
        };
        if ($sum !== null) {
            $sums[$sum]++;
        }
        if (count($lines) >= 20) {
            return;
        }
        // Never the query: it can hold a token. A long random part of the path can be one too.
        $path = substr($_SERVER['REQUEST_URI'] ?? '', 0, 2048);
        $path = (string) preg_replace('~^https?://[^/?#]*~i', '', $path);
        $path = substr($path, 0, strcspn($path, '?#'));
        $path = (string) preg_replace('~(?<=/)(?=[^/]*\d)[^/]{20,}~', '*', $path);
        if ($settings['address'] && in_array($does, ['refuse', 'would-refuse'], true)) {
            $more['address'] = substr((string) ($_SERVER['REMOTE_ADDR'] ?? ''), 0, 45);
        }
        $lines[] = ['does' => $does, 'reason' => $reason, 'path' => substr($path, 0, 200)] + $more;
    };
    $write = static function () use ($settings, &$lines, &$sums, &$passed): void {
        try {
            $all = array_filter(['files' => $passed] + $sums);
            if ($all) {
                $lines[] = ['does' => 'passed'] + $all;
            }
            if (!$lines) {
                return;
            }
            // One time for all of them, so that they stay together when an hour ends.
            $time = time();
            $json = static fn (array $line): string => json_encode(
                ['time' => $time] + $line,
                JSON_UNESCAPED_SLASHES | JSON_INVALID_UTF8_SUBSTITUTE | JSON_THROW_ON_ERROR,
            );
            $lines = array_map($json, $lines);
            $log = $settings['log'];
            if ($log === null) {
                foreach ($lines as $line) {
                    error_log("sokmo-uploads $line");
                }

                return;
            }
            clearstatcache(true, $log);
            // The folder belongs to the site, so anything can be there. Writing to a pipe would wait forever.
            if (is_link($log) || (file_exists($log) && !is_file($log))) {
                return;
            }
            $size = file_exists($log) ? filesize($log) : 0;
            if ($size >= $settings['log_bytes']) {
                return; // Its last line says that it is full.
            }
            $text = implode("\n", $lines) . "\n";
            if ($size + strlen($text) >= $settings['log_bytes']) {
                $text .= $json(['does' => 'missing', 'reason' => 'log-full']) . "\n";
            }
            $file = fopen($log, 'ab');
            // Whoever empties it has it for a moment. Nobody waits longer than 10 milliseconds: the lines can go
            // without the lock, and then at most some of them are lost.
            for ($try = 0; $try < 20 && !flock($file, LOCK_EX | LOCK_NB); $try++) {
                usleep(500);
            }
            fwrite($file, $text);
            fclose($file);
        } catch (Throwable) {
            // A log that cannot be written is no reason to stop a visitor.
        }
    };

    // A warning must not reach the page of the app. It ends the check of that one file instead.
    set_error_handler(static function (int $level, string $text, string $file, int $line): bool {
        if ($level & (E_DEPRECATED | E_USER_DEPRECATED)) {
            return true;
        }
        throw new ErrorException('', 0, $level, $file, $line);
    });
    try {
        // What the first bytes say, or '' for no picture. A photo with the wrong ending (HEIC named .jpg) is
        // common and harmless, so a rule asks "is it any picture?", not "is it the one in its name?".
        $picture = static fn (string $b): string => match (true) {
            str_starts_with($b, "\xFF\xD8\xFF") => 'jpg',
            str_starts_with($b, "\x89PNG\r\n\x1A\n") => 'png',
            str_starts_with($b, 'GIF87a'), str_starts_with($b, 'GIF89a') => 'gif',
            str_starts_with($b, 'RIFF') && substr($b, 8, 4) === 'WEBP' => 'webp',
            substr($b, 4, 4) === 'ftyp' => 'heif', // heic and avif
            str_starts_with($b, "\xFF\x0A"), str_starts_with($b, "\0\0\0\x0CJXL ") => 'jxl',
            str_starts_with($b, "\0\0\0\x0CjP  ") => 'jp2',
            str_starts_with($b, "II*\0"), str_starts_with($b, "MM\0*") => 'tiff',
            // These two begin with very little, so the next field counts too.
            str_starts_with($b, 'BM') && strlen($b) >= 18
                && in_array(unpack('V', $b, 14)[1], [12, 16, 40, 52, 56, 64, 108, 124], true) => 'bmp',
            preg_match('/^\0\0[\1\2]\0(?!\0\0)/', $b) === 1 => 'ico',
            default => '',
        };

        /*
         * The rules. First those that read the start, then those that read all. The first one that refuses ends it.
         *   does   refuse, or note: only a line in the log
         *   reads  start: check() gets the first 64 bytes, once.
         *          all: check() gets the file piece by piece. Each piece begins with the last 32 bytes before it,
         *          so a rule finds what is at most 33 bytes long.
         *   for    which files, from what is known: name, ext, size, picture (what the first bytes say)
         *   check  null when fine, or a reason
         */
        $script = '(?:php\d?|phps|phtml|pht|phar)';
        $server = '/^\.(?:htaccess|htpasswd|user\.ini)$/';
        $named = '/^(?:jpe?g|jpe|jfif|png|gif|webp|avif|bmp|ico|hei[cf])$/';
        $rules = [
            'script-name' => [
                'does' => 'refuse',
                'reads' => 'start',
                'for' => static fn (array $file): bool => true,
                'check' => static fn (array $file, string $bytes): ?string => match (1) {
                    preg_match("/\\.$script\$/", $file['name']) => 'script-name',
                    preg_match($server, $file['name']) => 'server-settings',
                    default => null,
                },
            ],
            // Only a note: the web server never runs it, and a screenshot can be named index.php.png.
            'script-inside-name' => [
                'does' => 'note',
                'reads' => 'start',
                'for' => static fn (array $file): bool => true,
                'check' => static fn (array $file, string $bytes): ?string
                    => preg_match("/\\.$script\\./", $file['name']) ? 'script-inside-name' : null,
            ],
            'no-picture' => [
                'does' => 'refuse',
                'reads' => 'start',
                'for' => static fn (array $file): bool => $file['size'] > 0 && preg_match($named, $file['ext']) === 1,
                'check' => static fn (array $file, string $bytes): ?string => $file['picture'] ? null : 'no-picture',
            ],
            'code-in-picture' => [
                'does' => 'refuse',
                'reads' => 'all',
                'for' => static fn (array $file): bool => $file['picture'] || preg_match($named, $file['ext']) === 1,
                // A photo has these bytes by chance too. "<?php" with white space: 1 of 1.8 million photos of 5 MB.
                // "<?=" alone: 1 of 3, so it counts only with 16 characters of text behind it: 1 of 16 million.
                // Not in formats that keep the colours as they are: a dark grey is the bytes "<?=" again and again.
                'check' => static function (array $file, string $bytes): ?string {
                    $echo = in_array($file['picture'], ['bmp', 'ico', 'tiff'], true) ? '' : '|=[\t\n\r -~]{16}';

                    return match (preg_match("/<\\?(?:php[ \\t\\r\\n]$echo)/i", $bytes)) {
                        1 => 'code-in-picture',
                        0 => null,
                        // False would be an error of the search. No arm for it: that throws, and the file passes.
                    };
                },
            ],
            'opens-with-scripts' => [
                'does' => 'note',
                'reads' => 'start',
                'for' => static fn (array $file): bool => preg_match('/^(?:svgz?|x?html?|xht|shtml|xml|xslt?)$/', $file['ext']) === 1,
                'check' => static fn (array $file, string $bytes): ?string => 'opens-with-scripts',
            ],
        ];

        $left = $settings['request_bytes'];
        $until = hrtime(true) + (int) ($settings['seconds'] * 1e9);

        // Gives [does, reason] for each thing found. A refused file has only that one, and no notes.
        $look = static function (array $file, string $temp) use ($rules, $picture, $settings, &$left, $until): array {
            $found = [];
            $stream = fopen($temp, 'rb');
            try {
                stream_set_read_buffer($stream, 0);
                $start = (string) fread($stream, 64);
                $file['picture'] = $picture($start);
                $whole = [];
                foreach ($rules as $rule) {
                    if (!$rule['for']($file)) {
                        continue;
                    }
                    if ($rule['reads'] === 'all') {
                        $whole[] = $rule;
                        continue;
                    }
                    $reason = $rule['check']($file, $start);
                    if ($reason !== null && !in_array($reason, $settings['off'], true)) {
                        if ($rule['does'] === 'refuse') {
                            return [['refuse', $reason]];
                        }
                        $found[] = ['note', $reason];
                    }
                }

                $piece = 65536;
                $size = fstat($stream)['size'];
                $most = min($settings['file_bytes'], $left);
                // A file that is too large for the limit: its start and its last piece.
                $part = $size > $most;
                $jump = $part && $most > $piece ? $most - $piece : null;
                $read = 0;
                $before = '';
                rewind($stream);
                while ($whole && $read < $most) {
                    if (hrtime(true) > $until) {
                        $part = true;
                        break;
                    }
                    if ($jump !== null && $read >= $jump) {
                        fseek($stream, $size - $piece);
                        $before = '';
                        $jump = null;
                    }
                    $bytes = fread($stream, min($piece, $most - $read, ($jump ?? PHP_INT_MAX) - $read));
                    if ($bytes === false || $bytes === '') {
                        break;
                    }
                    $read += strlen($bytes);
                    $left -= strlen($bytes);
                    $bytes = $before . $bytes;
                    foreach ($whole as $key => $rule) {
                        $reason = $rule['check']($file, $bytes);
                        if ($reason === null || in_array($reason, $settings['off'], true)) {
                            continue;
                        }
                        if ($rule['does'] === 'refuse') {
                            return [['refuse', $reason]];
                        }
                        $found[] = ['note', $reason];
                        unset($whole[$key]);
                    }
                    $before = substr($bytes, -32);
                }
                if ($whole && $part) {
                    $found[] = ['note', 'read-in-part'];
                }
            } finally {
                fclose($stream);
            }

            return $found;
        };

        $path = $_SERVER['REQUEST_URI'] ?? '';
        $path = substr($path, 0, strcspn($path, '?#'));
        $allowed = false;
        // One that can mean another page elsewhere is never allowed. The panel has the same rule.
        $clear = preg_match('~^[\w/.\~!$&\'()*+,;=:@-]*$~D', $path) && !preg_match('~/\.\.?(/|$)~D', $path);
        foreach ($clear ? $settings['allow'] : [] as $allow) {
            // "/import/*" is the page "/import" and everything below it.
            $page = str_ends_with($allow, '/*') ? substr($allow, 0, -2) : null;
            $allowed = $allowed || $path === ($page ?? $allow)
                || ($page !== null && str_starts_with($path, "$page/"));
        }

        // One field can hold one file, or a tree of them: photos[], team[3][photo].
        $walk = static function (&$name, &$temp, &$error, &$size, &$type)
            use (&$walk, &$passed, $look, $report, $on, $allowed, $server): void {
            if (is_array($name)) {
                foreach ($name as $key => $_) {
                    if (isset($temp[$key], $error[$key], $size[$key], $type[$key])) {
                        $walk($name[$key], $temp[$key], $error[$key], $size[$key], $type[$key]);
                    }
                }

                return;
            }
            if ($error !== UPLOAD_ERR_OK) {
                return;
            }
            $passed++; // Also with a note, unchecked, or on an allowed path: the app gets this file.
            $more = ['ext' => '', 'size' => (int) $size];
            try {
                // "A.PHP. " and "a.php" are the same file for some systems.
                $clean = strtolower(rtrim(ltrim($name, "\x00..\x20"), "\x00..\x20."));
                $ext = str_contains($clean, '.') ? substr(strrchr($clean, '.'), 1) : '';
                // An unknown ending can be a part of a person's name, so it does not go into the log.
                $known = '/^(?:php\d?|phps|phtml|pht|phar|htaccess|htpasswd|ini|jpe?g|jpe|jfif|png|gif|webp|avif|bmp'
                    . '|ico|hei[cf]|svgz?|x?html?|xht|shtml|xml|xslt?|pdf|zip|docx?|xlsx?|pptx?|csv|txt|mp4|mov|mp3)?$/';
                $more['ext'] = preg_match($known, $ext) ? $ext : 'other';
                $file = ['name' => $clean, 'ext' => $ext, 'size' => $size];
                // A page that has to take scripts still takes no file that changes how a server works.
                $found = match (true) {
                    !$allowed => $look($file, $temp),
                    preg_match($server, $clean) === 1 => [['refuse', 'server-settings']],
                    default => [],
                };
                foreach ($found as [$does, $reason]) {
                    if ($does === 'refuse' && $on) {
                        // The same as PHP does for a file that an extension stopped. PHP removes the file itself.
                        [$temp, $error, $size, $type] = ['', UPLOAD_ERR_EXTENSION, 0, ''];
                        $passed--;
                    }
                    $report($does === 'refuse' && !$on ? 'would-refuse' : $does, $reason, $more);
                }
            } catch (Throwable $e) {
                // Class and line only: a message can hold a path or a name.
                $report('error', 'passed-unchecked', $more + ['error' => $e::class, 'line' => $e->getLine()]);
            }
        };

        foreach ($_FILES as &$field) {
            if (isset($field['name'], $field['tmp_name'], $field['error'], $field['size'], $field['type'])) {
                $walk($field['name'], $field['tmp_name'], $field['error'], $field['size'], $field['type']);
            }
        }
    } catch (Throwable $e) {
        $report('error', 'passed-unchecked', ['error' => $e::class, 'line' => $e->getLine()]);
    } finally {
        $walk = null; // It holds itself, and would stay in memory until PHP cleans up.
        $write();
        restore_error_handler();
    }
};
