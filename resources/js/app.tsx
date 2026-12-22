import '../css/app.css';
import { createInertiaApp, http, router } from '@inertiajs/react';

import AppLayout from './layouts/AppLayout';
import { confirmingClient } from './lib/confirmIdentity';
import { watchFocus } from './lib/focus';
import { trackInputModality } from './lib/motion';

import { watchPanelConnection } from './lib/panelConnection';
import { watchTimeZone } from './lib/timeZone';
import { watchWorkspace } from './lib/workspace';

trackInputModality();
if (typeof window !== 'undefined') {
    watchFocus();
    watchTimeZone();
    watchWorkspace();
    watchPanelConnection();
}

/** Pages drawn without the panel's navbar. */
const standalonePages = new Set([
    'OAuth/Allowed',
    'OAuth/Authorize',
    'Auth/Invitation',
    'Auth/Login',
    'Auth/NoTeam',
    'Auth/Owner',
    'Auth/TwoFactorChallenge',
    'Error',
]);

void createInertiaApp({
    http: confirmingClient(http.getClient()),
    serverHead: true,
    layout: (name) => (standalonePages.has(name) ? undefined : AppLayout),
    progress: {
        color: '#2BCCB4',
    },
});

if (import.meta.env.DEV && typeof document !== 'undefined') {
    document.addEventListener('laravel:restarted', (event) => {
        event.preventDefault();
        router.reload();
    });
}
