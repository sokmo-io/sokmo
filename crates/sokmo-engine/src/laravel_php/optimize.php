<?php
// Runs `artisan optimize` in a release that may serve visitors at that moment. Laravel deletes each
// of its cache files before it writes the new one, and a request in between fails. So the new files
// are made beside the old ones and take their places at the end. When that fails, the old ones stay.
require 'vendor/autoload.php';
$app = require 'bootstrap/app.php';
$files = [
    'APP_CONFIG_CACHE' => $app->getCachedConfigPath(),
    'APP_ROUTES_CACHE' => $app->getCachedRoutesPath(),
    'APP_EVENTS_CACHE' => $app->getCachedEventsPath(),
];
$clean = function () use ($files) {
    foreach ($files as $file) {
        if (is_file("$file.next")) {
            unlink("$file.next");
        }
    }
};
$clean();
foreach ($files as $name => $file) {
    putenv("$name=$file.next");
}
passthru(escapeshellarg(PHP_BINARY).' artisan optimize --no-interaction', $status);
if ($status !== 0) {
    $clean();
    exit($status);
}
foreach ($files as $file) {
    if (is_file("$file.next")) {
        $done = rename("$file.next", $file);
    } else {
        // Laravel made none, so the old one must not go on.
        $done = ! is_file($file) || unlink($file);
    }
    if (! $done) {
        $clean();
        exit(1);
    }
}
