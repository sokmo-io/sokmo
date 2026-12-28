import { router } from '@inertiajs/react';

import { visitToast } from '@/components/Toast';

/** What the next build of the same commit gets that the last one did not have. */
export interface BuildWish {
    memory_mib?: number;
    extension?: string;
    /** Without the packages that the server keeps. */
    fresh?: true;
}

/** Builds the commit of a deploy once more, and leads to the new deploy. */
export function startBuild(deployment: string, wish: BuildWish, ended: () => void) {
    const toast = visitToast({ loading: 'Starting the build', failed: 'The build did not start.' });
    router.post(
        `/deployments/${deployment}/build`,
        { ...wish },
        {
            ...toast,
            onFinish: () => {
                ended();
                toast.onFinish();
            },
        },
    );
}
