import '../css/app.css';
import { createInertiaApp, http, router } from '@inertiajs/react';

import AppLayout from './layouts/AppLayout';
import { accountClient, watchAccountTheme } from './hooks/useAccountTheme';
import { startTheme } from './hooks/useTheme';
import { confirmingClient } from './lib/confirmIdentity';
import { watchFocus } from './lib/focus';
import { trackInputModality } from './lib/motion';
import { watchPageLoading } from './lib/pageLoading';
import { PREFETCH, watchPagesAhead } from './lib/pagesAhead';
import { watchPanelConnection, writesClient } from './lib/panelConnection';
import { teamClient } from './lib/shownTeam';
import { watchTimeZone } from './lib/timeZone';
import { watchWorkspace } from './lib/workspace';

trackInputModality();
if (typeof window !== 'undefined') {
    startTheme();
    watchAccountTheme();
    watchFocus();
    watchPageLoading();
    watchPagesAhead();
    watchTimeZone();
    watchWorkspace();
    watchPanelConnection();
}

/** Pages drawn without the panel's navbar. */
const standalonePages = new Set([
    'OAuth/Allowed',
    'OAuth/Authorize',
    'OAuth/Refused',
    'Auth/Invitation',
    'Auth/Login',
    'Auth/NoTeam',
    'Auth/Owner',
    'Auth/Rescue',
    'Auth/SecondFactor',
    'Auth/SetupLink',
    'Auth/TwoFactorChallenge',
    'Error',
]);

void createInertiaApp({
    http: writesClient(accountClient(teamClient(confirmingClient(http.getClient())))),
    serverHead: true,
    layout: (name) => (standalonePages.has(name) ? undefined : AppLayout),
    // The panel draws its own: lib/pageLoading.ts.
    progress: false,
    defaults: { prefetch: PREFETCH },
});

if (import.meta.env.DEV && typeof document !== 'undefined') {
    document.addEventListener('laravel:restarted', (event) => {
        event.preventDefault();
        router.reload();
    });
}
