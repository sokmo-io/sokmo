import { Link } from '@inertiajs/react';

import type { DeploymentRow } from '@/types/models';

export function AfterLiveWarning({ deployment }: { deployment: Pick<DeploymentRow, 'id' | 'failed_after_live_step'> }) {
    const { id, failed_after_live_step } = deployment;
    if (failed_after_live_step == null) return null;

    return (
        <Link
            href={`/deployments/${id}#step-${failed_after_live_step}`}
            className="tap-compact relative mt-0.5 block w-fit max-w-full text-[12px] text-attention-fg underline underline-offset-2"
        >
            The command after going live failed
        </Link>
    );
}
