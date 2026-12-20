import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { ActionBar } from '@/components/ActionBar';
import { Link, router, useForm, usePage } from '@inertiajs/react';
import { useEffect, useId, useRef, useState, type FormEvent } from 'react';

import { Check, ChevronsUpDown, Plus } from '@/components/icons';

import { cn } from '@/lib/cn';
import { initials } from '@/lib/format';
import type { PublicId } from '@/types/models';
import type { TeamOption, TeamRole } from '@/types/shared';

import { Button } from './Button';
import { Dialog } from './Dialog';
import { Field, TextInput } from './Field';
import { FormAlert } from './FormAlert';

const roleLabel: Record<TeamRole, string> = {
    owner: 'Owner',
    admin: 'Admin',
    deployer: 'Deployer',
    viewer: 'Viewer',
};

interface TeamSwitcherProps {
    /** The collapsed sidebar: just the team's initials, and the list opens in a dialog. */
    rail: boolean;
    /** Props for the rail tooltip, from the sidebar. */
    tip?: object;
}

/**
 * The current team, and a menu to switch to another one (POST /teams/{team}/switch) or create
 * one (POST /teams). In the full sidebar the menu opens in place under the button.
 */
export function TeamSwitcher({ rail, tip }: TeamSwitcherProps) {
    const page = usePage();
    const team = page.props.team ?? null;
    const teams: TeamOption[] = page.props.teams ?? (team ? [{ ...team, role: 'owner' }] : []);
    const [open, setOpen] = useState(false);
    const [creating, setCreating] = useState(false);
    const [switching, setSwitching] = useState<PublicId | null>(null);
    const [error, setError] = useState<string | null>(null);
    const menuId = useId();
    const rootRef = useRef<HTMLDivElement>(null);

    // The in-place menu closes on Escape and on a click anywhere else.
    useEffect(() => {
        if (!open || rail) {
            return;
        }
        const onPointer = (event: PointerEvent) => {
            if (!rootRef.current?.contains(event.target as Node)) {
                setOpen(false);
            }
        };
        const onKey = (event: KeyboardEvent) => {
            if (event.key === 'Escape') {
                event.preventDefault();
                setOpen(false);
                rootRef.current?.querySelector<HTMLElement>('button')?.focus();
            }
        };
        document.addEventListener('pointerdown', onPointer);
        document.addEventListener('keydown', onKey);
        return () => {
            document.removeEventListener('pointerdown', onPointer);
            document.removeEventListener('keydown', onKey);
        };
    }, [open, rail]);

    if (!team) {
        return null;
    }

    function switchTo(id: PublicId) {
        if (id === team?.id) {
            setOpen(false);
            return;
        }
        router.post(
            `/teams/${id}/switch`,
            {},
            {
                onStart: () => {
                    setSwitching(id);
                    setError(null);
                },
                onSuccess: () => setOpen(false),
                onError: (errors) => setError(Object.values(errors)[0] ?? 'Couldn’t switch teams.'),
                onFinish: () => setSwitching(null),
            },
        );
    }

    const list = (
        <div className="flex flex-col gap-1">
            <ul aria-label="Your teams" className="flex flex-col gap-px">
                {teams.map((option) => {
                    const current = option.id === team.id;
                    return (
                        <li key={option.id}>
                            <button
                                type="button"
                                onClick={() => switchTo(option.id)}
                                aria-current={current ? 'true' : undefined}
                                disabled={switching !== null}
                                className={cn(
                                    'flex min-h-9 w-full items-center gap-2 rounded-md px-2 py-1 text-left text-fg transition-colors duration-100 hover:bg-hover disabled:opacity-60',
                                    current && 'bg-selected',
                                )}
                            >
                                <TeamMark name={option.name} />
                                <span className="flex min-w-0 flex-1 flex-col leading-tight">
                                    <span className="truncate text-ui font-medium">{option.name}</span>
                                    <span className="text-xs text-fg-muted">
                                        {roleLabel[option.role] ?? option.role}
                                        {switching === option.id ? ' · switching…' : ''}
                                    </span>
                                </span>
                                {current && <Check size={14} aria-hidden="true" className="shrink-0 text-accent-fg" />}
                                {current && <span className="sr-only">(current team)</span>}
                            </button>
                        </li>
                    );
                })}
            </ul>
            <FormAlert messages={[error]} />
            <Link
                href="/settings/team"
                onClick={() => setOpen(false)}
                className="flex min-h-9 items-center rounded-md px-2 text-ui text-fg-2 hover:bg-hover"
            >
                Members and roles
            </Link>
            <button
                type="button"
                onClick={() => {
                    setOpen(false);
                    setCreating(true);
                }}
                className="flex min-h-8 items-center gap-2 rounded-md border-t border-line-muted px-2 pt-1 text-ui text-fg-muted hover:bg-hover hover:text-fg"
            >
                <Plus size={14} aria-hidden="true" />
                New workspace
            </button>
        </div>
    );

    return (
        <>
            {rail ? (
                <div className="flex justify-center px-2">
                    <button
                        type="button"
                        onClick={() => setOpen(true)}
                        aria-haspopup="dialog"
                        className="grid size-8 place-items-center rounded-md hover:bg-hover"
                        {...tip}
                    >
                        <TeamMark name={team.name} />
                        <span className="sr-only">Team: {team.name}. Switch team</span>
                    </button>
                    <Dialog open={open} onClose={() => setOpen(false)} title="Switch team" icon="team">
                        {list}
                    </Dialog>
                </div>
            ) : (
                <div ref={rootRef} className="relative mx-2 flex flex-col">
                    <button
                        type="button"
                        onClick={() => setOpen((value) => !value)}
                        aria-expanded={open}
                        aria-controls={menuId}
                        className="flex h-[34px] w-full items-center gap-2 rounded-md border border-line bg-panel px-2 text-left transition-colors duration-[120ms] hover:border-line-strong pointer-coarse:h-10"
                    >
                        <TeamMark name={team.name} />
                        <span className="min-w-0 flex-1 truncate text-[12px] text-fg-2">{team.name}</span>
                        <ChevronsUpDown size={14} aria-hidden="true" className="shrink-0 text-fg-2" />
                        <span className="sr-only">, switch team</span>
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
            )}
            <CreateTeamDialog open={creating} onClose={() => setCreating(false)} />
        </>
    );
}

/** A team's initials in a small rounded square. */
function TeamMark({ name }: { name: string }) {
    return (
        <span
            aria-hidden="true"
            className="grid size-[18px] shrink-0 place-items-center rounded-[4px] bg-raised font-mono text-[10px] font-medium text-fg"
        >
            {initials(name)}
        </span>
    );
}

function CreateTeamDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
    const form = useForm({ name: '' });
    const formRef = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(formRef, form.errors);

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        if (!form.data.name.trim()) {
            focusError();
            form.setError('name', 'Give the team a name, like “Acme” or “Side projects”.');
            return;
        }
        form.post('/teams', {
            onError: focusError,
            onSuccess: () => {
                form.reset();
                onClose();
            },
        });
    }

    return (
        <Dialog
            open={open}
            onClose={() => {
                form.clearErrors();
                onClose();
            }}
            title="New workspace"
            description="A team has its own servers, sites, tokens and alerts. You become its owner, and Sokmo switches you to it."
            icon="team"
            locked={form.processing}
        >
            <form ref={formRef} onSubmit={submit} noValidate className="flex flex-col gap-4">
                <Field label="Team name" error={form.errors.name}>
                    {({ id, describedBy, invalid }) => (
                        <TextInput
                            id={id}
                            data-autofocus
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            value={form.data.name}
                            maxLength={100}
                            onChange={(event) => {
                                form.setData('name', event.target.value);
                                if (form.errors.name && event.target.value.trim()) {
                                    form.clearErrors('name');
                                }
                            }}
                            autoComplete="off"
                        />
                    )}
                </Field>
                <ActionBar cancel={onClose} busy={form.processing}>
                    <Button type="submit" loading={form.processing} loadingText="Creating…">
                        Create workspace
                    </Button>
                </ActionBar>
            </form>
        </Dialog>
    );
}
