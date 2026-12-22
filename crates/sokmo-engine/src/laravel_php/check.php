<?php
// Runs in a release before its migrations, on the server and as the site's user. Composer's own check
// covers the PHP version, and by default no extension.
$stop = function (string $why) {
    fwrite(STDERR, $why.PHP_EOL);
    exit(1);
};
$read = fn (string $file) => is_file($file) ? json_decode(file_get_contents($file), true) : [];

if (is_file('vendor/composer/platform_check.php')) {
    try {
        require 'vendor/composer/platform_check.php';
    } catch (Throwable $error) {
        $stop($error->getMessage());
    }
}

$installed = $read('vendor/composer/installed.json');
$packages = $installed['packages'] ?? $installed;
$packages[] = $read('composer.json');
$needed = $given = [];
foreach ($packages as $package) {
    $needed += $package['require'] ?? [];
    // A polyfill stands in for an extension.
    $given += ($package['provide'] ?? []) + ($package['replace'] ?? []);
}
$named = fn (array $names) => array_map(fn ($name) => strtolower($name), $names);
$loaded = array_map(fn ($name) => 'ext-'.str_replace(' ', '-', $name), get_loaded_extensions());
$extensions = preg_grep('/^ext-/', $named(array_keys($needed)));
$missing = array_unique(array_diff($extensions, $named(array_keys($given)), $named($loaded)));
if ($missing) {
    $names = implode(', ', array_map(fn ($name) => substr($name, 4), $missing));
    $stop('This release needs PHP extensions that PHP '.PHP_VERSION." on this server does not have: $names.");
}
echo 'PHP '.PHP_VERSION.' has what this release needs.'.PHP_EOL;
