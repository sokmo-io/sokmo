import { router, usePage } from '@inertiajs/react';
import { useCallback, useId, useRef, useState } from 'react';

import { Check, ChevronsUpDown } from '@/components/icons';
import { useDismiss } from '@/hooks/useDismiss';
import { useRovingFocus } from '@/hooks/useRovingFocus';
import { cn } from '@/lib/cn';
import type { PublicId } from '@/types/models';
import type { Project } from '@/types/shared';

import { Dialog } from './Dialog';
import { Icon } from './Icon';
import { notify } from './Toast';

/** The project the lists are filtered to, or undefined while every project shows. */
export function useCurrentProject(): Project | undefined {
    const { projects = [], current_project } = usePage().props;
    return projects.length > 1 ? projects.find((project) => project.id === current_project) : undefined;
}

interface ProjectSwitcherProps {
    /** The collapsed sidebar: an icon, and the list opens in a dialog. */
    rail?: boolean;
    /** Props for the rail tooltip, from the sidebar. */
    tip?: object;
}

/** Filters the overview and the lists to one project (PUT /project-switch). Hidden while the team has only one. */
export function ProjectSwitcher({ rail = false, tip }: ProjectSwitcherProps) {
    const { projects = [] } = usePage().props;
    const current = useCurrentProject();
    const [open, setOpen] = useState(false);
    const [switching, setSwitching] = useState<PublicId | null | undefined>();
    const menuId = useId();
    const rootRef = useRef<HTMLDivElement>(null);
    const close = useCallback(() => setOpen(false), []);
    const { row, item } = useRovingFocus(current?.id ?? 'all');
    useDismiss(rootRef, open && !rail, close);

    if (projects.length < 2) return null;

    function switchTo(id: PublicId | null) {
        if (id === (current?.id ?? null)) {
            close();
            return;
        }
        router.put(
            '/project-switch',
            { project_id: id },
            {
                onStart: () => setSwitching(id),
                onSuccess: close,
                onError: () => notify('error', 'Couldn’t switch projects.'),
                onFinish: () => setSwitching(undefined),
            },
        );
    }

    const label = current?.name ?? 'All projects';
    const list = (
        <ul aria-label="Projects" className="flex max-h-80 flex-col gap-px overflow-y-auto">
            {[{ id: null, name: 'All projects' }, ...projects].map((option) => {
                const selected = option.id === (current?.id ?? null);
                return (
                    <li key={option.id ?? 'all'}>
                        <button
                            type="button"
                            {...item(option.id ?? 'all')}
                            onClick={() => switchTo(option.id)}
                            aria-current={selected ? 'true' : undefined}
                            disabled={switching !== undefined}
                            className={cn(
                                'flex min-h-9 w-full items-center gap-2 rounded-md px-2 py-1 text-left text-ui text-fg transition-colors duration-100 hover:bg-hover disabled:opacity-60 pointer-coarse:min-h-11',
                                selected && 'bg-selected',
                            )}
                        >
                            <span className="min-w-0 flex-1 truncate">
                                {option.name}
                                {switching === option.id ? ' · switching…' : ''}
                            </span>
                            {selected && <Check size={14} aria-hidden="true" className="shrink-0 text-accent-fg" />}
                        </button>
                    </li>
                );
            })}
        </ul>
    );

    if (rail)
        return (
            <div className="mt-1 flex justify-center px-2">
                <button
                    type="button"
                    onClick={() => setOpen(true)}
                    aria-haspopup="dialog"
                    className="grid size-8 place-items-center rounded-md text-fg-2 hover:bg-hover hover:text-fg"
                    {...tip}
                >
                    <Icon name="folder" />
                    <span className="sr-only">Project: {label}. Switch project</span>
                </button>
                <Dialog open={open} onClose={close} title="Switch project" icon="folder">
                    {list}
                </Dialog>
            </div>
        );

    return (
        <div ref={rootRef} {...row} className="relative mx-2 mt-1.5 flex flex-col">
            <button
                type="button"
                data-roving=""
                onClick={() => setOpen((value) => !value)}
                aria-expanded={open}
                aria-controls={menuId}
                className="flex h-[34px] w-full items-center gap-2 rounded-md border border-line bg-panel px-2 text-left text-fg-2 transition-colors duration-[120ms] hover:border-line-strong pointer-coarse:h-11"
            >
                <span className="grid size-[18px] shrink-0 place-items-center">
                    <Icon name="folder" size={14} />
                </span>
                <span className="min-w-0 flex-1 truncate text-[12px]">{label}</span>
                <ChevronsUpDown size={14} aria-hidden="true" className="shrink-0" />
                <span className="sr-only">, switch project</span>
            </button>
            {open && (
                <div
                    id={menuId}
                    className="ui-popover origin-top max-lg:static lg:absolute top-full right-0 left-0 z-30 mt-1 rounded-lg bg-overlay p-1 shadow-overlay"
                >
                    {list}
                </div>
            )}
        </div>
    );
}
