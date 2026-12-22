import { router, usePage } from '@inertiajs/react';
import { useState } from 'react';

import { cn } from '@/lib/cn';
import type { PublicId } from '@/types/models';
import type { Project } from '@/types/shared';

import { named, Picker } from '@/components/Picker';

/** Visits the same page for one project, or for all. A site or server of the old choice, and the page number, go. */
function visit(id: PublicId | null, options: { onStart: () => void; onFinish: () => void }) {
    const url = new URL(window.location.href);
    ['project', 'site', 'server', 'cursor'].forEach((name) => url.searchParams.delete(name));
    if (id) url.searchParams.set('project', id);
    router.get(
        url.pathname + url.search,
        {},
        {
            preserveScroll: true,
            ...options,
            // The page starts fresh, so the keyboard goes back to where it was.
            onSuccess: () =>
                window.requestAnimationFrame(() =>
                    document.querySelector<HTMLElement>('[data-project-filter]')?.focus({ preventScroll: true }),
                ),
        },
    );
}

/** `?project=` on a list: what it is filtered by, and the way to change it. Nothing while the team has one project. */
export function ProjectFilter({ project, className }: { project?: Project | null; className?: string }) {
    const { projects = [] } = usePage().props;
    const [busy, setBusy] = useState(false);
    if (projects.length < 2) return null;

    return (
        <Picker
            data-project-filter=""
            label="Project"
            size="bar"
            value={project?.id ?? ''}
            text={project?.name ?? 'All projects'}
            disabled={busy}
            searchPlaceholder="Find a project"
            options={[{ value: '', label: 'All projects' }, ...named(projects)]}
            onChange={(id) => visit(id || null, { onStart: () => setBusy(true), onFinish: () => setBusy(false) })}
            className={cn(
                'max-w-64 shrink-0 self-start',
                project && 'border-accent-line bg-accent-muted hover:border-accent-fg light:bg-accent-muted',
                className,
            )}
        />
    );
}
