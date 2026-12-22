import { useForm, usePage } from '@inertiajs/react';
import { useState, type ReactNode } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Dialog } from '@/components/Dialog';
import { Field, Select, TextInput } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import type { Selection } from '@/hooks/useSelection';
import { formatNumber, plural } from '@/lib/format';
import type { PublicId } from '@/types/models';

type Kind = 'server' | 'site';
interface Item {
    id: PublicId;
    name: string;
}

const NEW = 'new';

interface MoveToProjectProps {
    open: boolean;
    onClose: () => void;
    kind: Kind;
    items: Item[];
    /** The project all of them are in, when that is known: it is no place to move to. */
    from?: PublicId;
    onMoved?: () => void;
}

/** Moves servers or sites to a project of the team, or to a new one. */
export function MoveToProject({ open, onClose, kind, items, from, onMoved }: MoveToProjectProps) {
    const what = items.length === 1 ? items[0].name : plural(items.length, kind);
    return (
        <Dialog
            open={open}
            onClose={onClose}
            title={<span className="[overflow-wrap:anywhere]">Move {what}</span>}
            description={
                kind === 'server'
                    ? 'Sites in the same project as their server move with it. Nothing changes on the servers.'
                    : 'Only the project changes. Sites stay on their servers and keep running.'
            }
        >
            <MoveForm kind={kind} items={items} from={from} onClose={onClose} onMoved={onMoved} />
        </Dialog>
    );
}

function MoveForm({ kind, items, from, onClose, onMoved }: Omit<MoveToProjectProps, 'open'>) {
    const { projects = [] } = usePage().props;
    const places = projects.filter((project) => project.id !== from && projects.length > 1);
    // Servers that share databases with these. They were named by the last answer and go with the next press.
    const [linked, setLinked] = useState<Item[]>([]);
    // With several places to go, a person picks one, so Enter never moves a long list by accident.
    const only = places.length === 0 ? NEW : places.length === 1 ? places[0].id : '';
    const form = useForm({ target: only, project_name: '' });
    const errors = form.errors as Record<string, string | undefined>;
    const fresh = form.data.target === NEW;

    function change(field: 'target' | 'project_name', value: string) {
        form.clearErrors();
        form.setData(field, value);
    }

    return (
        <form
            className="grid gap-4"
            onSubmit={(event) => {
                event.preventDefault();
                form.transform(({ target, project_name }) => ({
                    [`${kind}s`]: [...items, ...linked].map((item) => item.id),
                    ...(target === NEW ? { project_name } : { project_id: target }),
                }));
                form.put(`/${kind}-projects`, {
                    preserveScroll: true,
                    preserveState: true,
                    onFlash: ({ linked_servers }) => {
                        if (linked_servers?.length) setLinked(linked_servers);
                    },
                    onSuccess: () => {
                        onClose();
                        onMoved?.();
                    },
                });
            }}
        >
            <Field label="Project" error={errors.project_id}>
                {({ id, describedBy, invalid }) => (
                    <Select
                        id={id}
                        aria-describedby={describedBy}
                        aria-invalid={invalid}
                        data-autofocus
                        value={form.data.target}
                        onChange={(event) => change('target', event.target.value)}
                    >
                        {form.data.target === '' && (
                            <option value="" disabled>
                                Choose a project
                            </option>
                        )}
                        {places.map((project) => (
                            <option key={project.id} value={project.id}>
                                {project.name}
                            </option>
                        ))}
                        <option value={NEW}>New project…</option>
                    </Select>
                )}
            </Field>
            {fresh && (
                <Field label="Name of the new project" error={errors.project_name}>
                    {({ id, describedBy, invalid }) => (
                        <TextInput
                            id={id}
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            required
                            maxLength={60}
                            placeholder="Storefront"
                            value={form.data.project_name}
                            onChange={(event) => change('project_name', event.target.value)}
                        />
                    )}
                </Field>
            )}
            <FormAlert messages={[errors.servers, errors.sites]} />
            <ActionBar cancel={onClose} busy={form.processing}>
                <Button type="submit" disabled={form.data.target === ''} loading={form.processing}>
                    {linked.length === 0
                        ? `Move ${items.length === 1 ? kind : plural(items.length, kind)}`
                        : linked.length === 1
                          ? `Move with ${linked[0].name}`
                          : `Move all ${plural(items.length + linked.length, kind)}`}
                </Button>
            </ActionBar>
        </form>
    );
}

/** Starts and ends choosing rows. */
export function SelectButton({ selection }: { selection: Selection }) {
    return (
        <Button
            variant="default"
            data-select-rows=""
            aria-pressed={selection.on}
            className="aria-pressed:border-accent-line aria-pressed:bg-accent-muted"
            onClick={selection.on ? selection.stop : selection.start}
        >
            Select
        </Button>
    );
}

interface SelectionBarProps {
    selection: Selection;
    kind: Kind;
    /** What the list shows now, after its search and filters. */
    shown: PublicId[];
    /** Every row of the page by id, for the names in the dialog. */
    items: Item[];
}

/** While rows are being chosen: how many, all that show, and what to do with them. */
export function SelectionBar({ selection, kind, shown, items }: SelectionBarProps) {
    const [moving, setMoving] = useState(false);
    return (
        <>
            <ChosenBar selection={selection} shown={shown}>
                <Button className="shrink-0" disabled={selection.chosen.size === 0} onClick={() => setMoving(true)}>
                    Move…
                </Button>
            </ChosenBar>
            <MoveToProject
                open={moving}
                onClose={() => setMoving(false)}
                kind={kind}
                items={items.filter((item) => selection.chosen.has(item.id))}
                onMoved={() => stopChoosing(selection)}
            />
        </>
    );
}

export function stopChoosing(selection: Selection) {
    selection.stop();
    document.querySelector<HTMLElement>('[data-select-rows]')?.focus({ preventScroll: true });
}

interface ChosenBarProps extends Pick<SelectionBarProps, 'selection' | 'shown'> {
    /** What to do with the chosen rows. */
    children: ReactNode;
}

export function ChosenBar({ selection, shown, children }: ChosenBarProps) {
    const { chosen, on, set } = selection;
    if (!on) return null;
    const hidden = [...chosen].filter((id) => !shown.includes(id)).length;
    const all = chosen.size - hidden === shown.length;
    return (
        <ActionBar sticky>
            <Button variant="default" className="shrink-0" onClick={() => stopChoosing(selection)}>
                Cancel
            </Button>
            <div className="mr-auto flex min-w-0 text-ui max-sm:flex-col sm:gap-2">
                <span role="status" className="num text-fg-2">
                    {formatNumber(chosen.size)} selected
                    {hidden > 0 && <span className="text-fg-muted"> · {formatNumber(hidden)} not shown</span>}
                </span>
                <button
                    type="button"
                    onClick={() => set(all ? [] : [...new Set([...chosen, ...shown])])}
                    disabled={shown.length === 0}
                    className="tap-compact rounded-sm text-left text-accent-fg hover:underline disabled:opacity-50"
                >
                    {all && chosen.size > 0 ? 'Clear' : `Select all ${formatNumber(shown.length)}`}
                </button>
            </div>
            {children}
        </ActionBar>
    );
}
