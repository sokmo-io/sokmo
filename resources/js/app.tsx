import '../css/app.css';
import { createInertiaApp, router } from '@inertiajs/react';

import AppLayout from './layouts/AppLayout';

/** Pages drawn without the panel's navbar. */
const standalonePages = new Set(['Auth/Login', 'Auth/TwoFactorChallenge', 'Error']);

void createInertiaApp({
    serverHead: true,
    layout: (name) => (standalonePages.has(name) ? undefined : AppLayout),
    progress: {
        color: '#E8742A',
    },
});

if (import.meta.env.DEV && typeof document !== 'undefined') {
    document.addEventListener('laravel:restarted', (event) => {
        event.preventDefault();
        router.reload();
    });
}
