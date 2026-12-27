import { router } from '@inertiajs/react';
import { useState } from 'react';

import type { RestartableDaemon } from '@/types/models';

export type RestartTarget = RestartableDaemon | 'all';

export const restartWords: Record<RestartTarget, { question: string; what: string; effect: string }> = {
    web: {
        question: 'Restart the web server?',
        what: 'the web server',
        effect: 'Requests that arrive in the second it takes may fail.',
    },
    worker: {
        question: 'Restart the queue worker?',
        what: 'the queue worker',
        effect: 'A job that is running now stops and goes back on the queue.',
    },
    all: {
        question: 'Restart everything of this site?',
        what: 'the web server and the queue worker',
        effect: 'Requests that arrive in the second it takes may fail, and a job that is running now goes back on the queue. The scheduler starts fresh every minute by itself.',
    },
};

export const isRestartTarget = (value: string): value is RestartTarget => Object.hasOwn(restartWords, value);

export interface SiteRestart {
    /** What restarts now. */
    running: RestartTarget | null;
    error: string | null;
    run: (target: RestartTarget) => void;
    /** What the dialog asks about. The buttons under Processes have their own. */
    asking: RestartTarget | null;
    ask: (target: RestartTarget | null) => void;
}

export function useSiteRestart(siteId: string): SiteRestart {
    const [running, setRunning] = useState<RestartTarget | null>(null);
    const [error, setError] = useState<string | null>(null);
    const [asking, ask] = useState<RestartTarget | null>(null);

    function run(target: RestartTarget) {
        router.post(
            `/sites/${siteId}/restart`,
            // Without a name, both restart.
            target === 'all' ? {} : { daemon: target },
            {
                preserveScroll: true,
                onStart: () => {
                    setRunning(target);
                    setError(null);
                },
                onError: (errors) => setError(errors.daemon ?? Object.values(errors)[0] ?? 'Couldn’t restart it.'),
                onFinish: () => {
                    setRunning(null);
                    ask(null);
                },
            },
        );
    }
    return { running, error, run, asking, ask };
}
