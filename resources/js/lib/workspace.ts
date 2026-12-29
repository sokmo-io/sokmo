import { router } from '@inertiajs/react';
import { clearToasts } from '@/components/Toast';
import { panelConnected } from './panelConnection';

let leaving = false;

function invalidate() {
    router.clearHistory();
    clearToasts();
    panelConnected();
}

/** Loads the panel again in the team of now. What this page shows belongs to another one. */
export function leavePage() {
    if (leaving) return;
    leaving = true;
    invalidate();
    document.body.hidden = true;
    location.replace('/');
}

export function watchWorkspace() {
    try {
        localStorage.removeItem('sokmo:recents');
    } catch {
        // Private browsing can block storage.
    }
    const channel = typeof BroadcastChannel === 'undefined' ? null : new BroadcastChannel('sokmo:workspace');
    channel?.addEventListener('message', leavePage);
    window.addEventListener('pageshow', (event) => {
        if (!event.persisted) return;
        leaving = false;
        leavePage();
    });
    router.on('navigate', ({ detail: { page } }) => {
        if (!page.props.auth?.user) invalidate();
    });
    router.on('start', ({ detail: { visit } }) => {
        const path = visit.url.pathname;
        const leaves =
            visit.method === 'post'
                ? /^\/(logout|teams(?:\/[^/]+\/switch)?)$/.test(path)
                : visit.method === 'delete' && path === '/settings/security/sessions';
        if (!leaves) return;
        invalidate();
        const unsubscribe = router.on('finish', ({ detail }) => {
            if (detail.visit !== visit) return;
            unsubscribe();
            if (visit.completed) channel?.postMessage('changed');
        });
    });
    // An invitation that was not accepted answers with its own page again, and then nothing changed here.
    router.on('start', ({ detail: { visit } }) => {
        if (
            !['post', 'put'].includes(visit.method) ||
            !/^\/invitation(\/(account|replacement))?$/.test(visit.url.pathname)
        )
            return;
        const stops = [
            router.on('success', ({ detail }) => {
                if (detail.visitId !== visit.id) return;
                if (!['Auth/Invitation', 'Auth/Login', 'Error'].includes(detail.page.component))
                    channel?.postMessage('changed');
            }),
            router.on('finish', ({ detail }) => {
                if (detail.visit === visit) stops.forEach((stop) => stop());
            }),
        ];
    });
}
