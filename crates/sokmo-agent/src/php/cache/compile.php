<?php

// Managed by the sokmo-agent package. It compiles the files that visitors use now, in the release that comes next. It
// runs none of them. Only the agent asks for it: no web server knows this file.

(static function (): void {
    header('Content-Type: application/json');
    // Two files with the same function are fine in an app that loads one of them. Here they would fill its log.
    error_reporting(0);
    $status = function_exists('opcache_get_status') ? opcache_get_status(true) : false;
    $live = "{$_SERVER['SOKMO_BASE']}/releases/{$_SERVER['SOKMO_LIVE']}/";
    $next = "{$_SERVER['SOKMO_BASE']}/releases/{$_SERVER['SOKMO_NEXT']}/";
    $files = array_filter(array_keys($status['scripts'] ?? []), static fn (string $path): bool => str_starts_with($path, $live));
    // PHP names them in an order that changes with each new file.
    sort($files);
    $compiled = 0;
    // Then the process is free for a visitor again. At least one file, so that each question gets further.
    $end = hrtime(true) + 250_000_000;
    for ($at = (int) $_SERVER['SOKMO_FROM']; $at < count($files);) {
        $file = $next.substr($files[$at++], strlen($live));
        if (is_file($file) && ! opcache_is_script_cached($file)) {
            try {
                opcache_compile_file($file);
            } catch (Throwable) {
                // Whoever loads it sees that too.
            }
            $compiled += (int) opcache_is_script_cached($file);
        }
        if (hrtime(true) > $end) {
            break;
        }
    }
    echo json_encode(['compiled' => $compiled, 'next' => $at, 'done' => $at >= count($files)]);
})();
