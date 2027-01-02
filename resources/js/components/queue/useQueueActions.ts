import { router } from '@inertiajs/react';
import { useState } from 'react';

type QueueAction = 'retry' | 'retry_all' | 'forget' | 'flush';

export interface QueueActions {
    busy: boolean;
    /** The action and the job, such as `retry 42`. */
    running: string | null;
    error?: string;
    run: (action: QueueAction, job_id?: string) => void;
}

/** Retries and deletes failed jobs, one request at a time. `only`: what the page reads again after it. */
export function useQueueActions(siteId: string, only: string[]): QueueActions {
    const [running, setRunning] = useState<string | null>(null);
    const [error, setError] = useState<string>();
    const busy = running !== null;

    function run(action: QueueAction, job_id?: string) {
        if (busy) return;
        setError(undefined);
        setRunning(`${action} ${job_id ?? ''}`);
        router.post(
            `/sites/${siteId}/queue`,
            { action, job_id },
            {
                only,
                preserveScroll: true,
                onError: (errors) => setError(errors.queue ?? errors.job_id ?? 'Could not update the queue.'),
                onFinish: () => setRunning(null),
            },
        );
    }
    return { busy, running, error, run };
}
