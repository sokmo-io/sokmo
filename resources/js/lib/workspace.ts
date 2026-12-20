import { router } from '@inertiajs/react';
import { clearToasts } from '@/components/Toast';
import { panelConnected } from './panelConnection';

export function watchWorkspace() {
    try {
        localStorage.removeItem('sokmo:recents');
    } catch {
        // Private browsing can block storage.
    }
    const channel = typeof BroadcastChannel === 'undefined' ? null : new BroadcastChannel('sokmo:workspace');
    function invalidate() {
        router.clearHistory();
        clearToasts();
        panelConnected();
    }
    function leave() {
        invalidate();
        document.body.hidden = true;
        location.replace('/');
    }
    channel?.addEventListener('message', leave);
    window.addEventListener('pageshow', (event) => {
        if (event.persisted) leave();
    });
    router.on('navigate', ({ detail: { page } }) => {
        if (!page.props.auth?.user) invalidate();
    });
    router.on('start', ({ detail: { visit } }) => {
        if (visit.method !== 'post' || !/^\/(logout|teams(?:\/[^/]+\/switch)?)$/.test(visit.url.pathname)) return;
        invalidate();
        const unsubscribe = router.on('finish', ({ detail }) => {
            if (detail.visit !== visit) return;
            unsubscribe();
            if (visit.completed) channel?.postMessage('changed');
        });
    });
}
