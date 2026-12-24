import { router } from '@inertiajs/react';
import { useEffect } from 'react';

/** Asks the server every five seconds whether an owner signed in. The setup starts when somebody did. */
export function useSignInWatch(server: string, active: boolean): void {
    useEffect(() => {
        if (!active) return;
        let asking = false;
        const timer = window.setInterval(() => {
            if (asking || document.hidden) return;
            asking = true;
            router.post(
                `/servers/${server}/sign-in`,
                {},
                {
                    only: ['server', 'steps'],
                    async: true,
                    showProgress: false,
                    preserveScroll: true,
                    preserveState: true,
                    preserveErrors: true,
                    // The next question is five seconds away.
                    onHttpException: () => false,
                    onNetworkError: () => false,
                    onFinish: () => {
                        asking = false;
                    },
                },
            );
        }, 5000);
        return () => window.clearInterval(timer);
    }, [server, active]);
}
