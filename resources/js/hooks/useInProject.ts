import { usePage } from '@inertiajs/react';

import type { Project } from '@/types/shared';

/** Adds the project the page is filtered by to a link, so the next list shows the same project. */
export function useInProject(): (path: string) => string {
    const project = (usePage().props as { project?: Project | null }).project;
    return (path) => (project ? `${path}${path.includes('?') ? '&' : '?'}project=${project.id}` : path);
}
