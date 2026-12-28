<?php

// Managed by the sokmo-agent package. It says what the PHP of a site keeps in its OPcache. Only the agent asks for it:
// no web server knows this file.

(static function (): void {
    header('Content-Type: application/json');
    $status = function_exists('opcache_get_status') ? @opcache_get_status(true) : false;
    if (! is_array($status) || ! isset($status['scripts'])) {
        echo '{}';

        return;
    }
    $since = (int) $_SERVER['SOKMO_SINCE'];
    // The time of the inode, because a copy can bring an older time of the file along.
    $is_new = static fn (string $file): bool => ($time = @filectime($file)) === false || $time >= $since;

    $base = $_SERVER['SOKMO_BASE'].'/';
    $releases = [];
    $through = $changed = 0;
    foreach ($status['scripts'] as $path => $script) {
        $file = str_starts_with($path, 'phar://') ? substr($path, 7) : $path;
        $rest = str_starts_with($file, $base) ? substr($file, strlen($base)) : '';
        if (preg_match('~^releases/([^/]+)/(.+)$~s', $rest, $part)) {
            $releases[$part[1]]['bytes'] = ($releases[$part[1]]['bytes'] ?? 0) + $script['memory_consumption'];
            $releases[$part[1]]['files'] = ($releases[$part[1]]['files'] ?? 0) + 1;
            // PHP keeps where such a name led for as long as it runs.
            $through += (int) opcache_is_script_cached("{$base}current/{$part[2]}");
        } else {
            $changed += (int) $is_new($file);
        }
    }

    $settings = explode(':', $_SERVER['SOKMO_SETTINGS']);
    $read = array_filter([php_ini_loaded_file(), ...array_map(trim(...), explode(',', (string) php_ini_scanned_files()))]);
    $folders = array_filter([PHP_CONFIG_FILE_SCAN_DIR, ...array_map(dirname(...), $read)], is_dir(...));
    $settings = array_unique([...$settings, ...$read, ...$folders]);

    $memory = $status['memory_usage'];
    $counts = $status['opcache_statistics'];
    echo json_encode([
        'full' => $status['cache_full'] || $status['restart_pending'] || $status['restart_in_progress'],
        'used' => $memory['used_memory'],
        'free' => $memory['free_memory'],
        'wasted' => $memory['wasted_memory'],
        'names' => $counts['num_cached_keys'],
        'most_names' => $counts['max_cached_keys'],
        'releases' => (object) $releases,
        'through_current' => $through,
        'changed' => $changed,
        'settings' => count(array_filter($settings, $is_new)),
        'preloads' => (string) ini_get('opcache.preload') !== '',
        'jit' => (bool) ($status['jit']['on'] ?? false),
        'apcu' => function_exists('apcu_enabled') && apcu_enabled(),
    ]);
})();
