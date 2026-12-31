import { Link } from '@inertiajs/react';

import { GuideLink } from '@/components/GuideLink';
import type { RestoreHelp } from '@/types/models';

export function RestoreHelpLink({ help }: { help?: RestoreHelp }) {
    if (!help) return null;
    return (
        <span className="mt-1 block">
            {help === 'by_hand' ? (
                <GuideLink to="restore-by-hand" />
            ) : (
                <Link className="text-fg underline underline-offset-3" href={`/servers/${help.server}`}>
                    Open the server page
                </Link>
            )}
        </span>
    );
}
