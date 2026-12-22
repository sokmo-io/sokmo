import { router } from '@inertiajs/react';
import { useState } from 'react';

import { Button } from './Button';
import { Icon } from './Icon';

/** One quiet line over a long list of sites that are all in the first project. Closed once, it stays closed. */
export function ProjectsHint({ onSelect }: { onSelect: () => void }) {
    const [closed, setClosed] = useState(false);
    if (closed) return null;
    return (
        <aside
            aria-label="Projects"
            className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-lg border border-line-muted px-4 py-2 text-ui text-fg-2"
        >
            <Icon name="folder" size={15} className="shrink-0 text-fg-muted max-sm:hidden" />
            <p className="min-w-0 flex-[1_1_16rem]">
                Many sites? Put them in projects, one for each product or client. Then you can filter by project.
            </p>
            <div className="ml-auto flex gap-2">
                <Button size="sm" variant="default" onClick={onSelect}>
                    Select sites
                </Button>
                <Button
                    size="sm"
                    variant="invisible"
                    onClick={() => {
                        setClosed(true);
                        router.delete('/project-hint', {
                            preserveScroll: true,
                            preserveState: true,
                            onError: () => setClosed(false),
                        });
                    }}
                >
                    Don’t show again
                </Button>
            </div>
        </aside>
    );
}
