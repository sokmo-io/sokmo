import { router, usePage } from '@inertiajs/react';
import { useState } from 'react';

import { cn } from '@/lib/cn';
import type { PublicId } from '@/types/models';
import type { Project } from '@/types/shared';

import { control } from './Field';
import { Icon } from './Icon';
import { X } from './icons';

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

/** `?project=` on a list: what it is filtered by, or a way to filter it. Nothing while the team has one project. */
export function ProjectFilter({ project, className }: { project?: Project | null; className?: string }) {
    const { projects = [] } = usePage().props;
    const [busy, setBusy] = useState(false);
    const options = { onStart: () => setBusy(true), onFinish: () => setBusy(false) };
    if (projects.length < 2) return null;

    if (project)
        return (
            <button
                type="button"
                data-project-filter=""
                disabled={busy}
                onClick={() => visit(null, options)}
                className={cn(
                    'ui-press inline-flex h-8 max-w-full min-w-0 items-center gap-1.5 self-start rounded-md border border-accent-line bg-accent-muted pr-2 pl-2.5 text-ui text-fg hover:border-accent-fg disabled:opacity-60 pointer-coarse:h-11',
                    className,
                )}
            >
                <Icon name="folder" size={14} className="shrink-0 text-accent-fg" />
                <span className="trim-text shrink-0 text-fg-2">Project:</span>
                <span className="truncate font-medium" title={project.name}>
                    {project.name}
                </span>
                <X size={14} aria-hidden="true" className="shrink-0 text-fg-2" />
                <span className="sr-only">, remove this filter</span>
            </button>
        );

    return (
        <label className={cn('flex max-w-full min-w-0 self-start max-sm:w-full', className)}>
            <span className="sr-only">Project</span>
            <select
                data-project-filter=""
                value=""
                disabled={busy}
                onChange={(event) => visit(event.target.value, options)}
                className={cn(control, 'pr-8 sm:w-auto sm:max-w-64 max-sm:min-h-11')}
            >
                <option value="">All projects</option>
                {projects.map(({ id, name }) => (
                    <option key={id} value={id}>
                        {name}
                    </option>
                ))}
            </select>
        </label>
    );
}
