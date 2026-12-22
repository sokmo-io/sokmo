import { useForm } from '@inertiajs/react';
import { useEffect, useRef, useState, type FormEvent } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Field, Select, TextArea, TextInput } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { Plus } from '@/components/icons';
import { Menu, type MenuItem } from '@/components/Menu';
import { StatusChip } from '@/components/SettingsNav';
import { Time } from '@/components/Time';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { plural } from '@/lib/format';
import { incidentLabel } from '@/lib/statusPages';
import { compact } from '@/lib/validate';
import type { IncidentNote, IncidentState, SiteIncident, StatusPageDetail } from '@/types/models';

type Task =
    | { kind: 'open'; site?: string }
    | { kind: 'note'; incident: SiteIncident }
    | { kind: 'edit-note'; incident: SiteIncident; note: IncidentNote }
    | { kind: 'rename'; incident: SiteIncident }
    | { kind: 'delete'; incident: SiteIncident };

const STATES: IncidentState[] = ['investigating', 'identified', 'monitoring', 'resolved'];

export function StatusIncidents({
    page,
    incidents,
    canDeploy,
}: {
    page: StatusPageDetail;
    incidents: SiteIncident[];
    canDeploy: boolean;
}) {
    const [task, setTask] = useState<Task | null>(null);

    // "Tell visitors" on a site that is down hands over here: `?tell=<site>`, dropped once used.
    useEffect(() => {
        const url = new URL(window.location.href);
        const site = url.searchParams.get('tell');
        if (!site) return;
        url.searchParams.delete('tell');
        window.history.replaceState(window.history.state, '', `${url.pathname}${url.search}${url.hash}`);
        if (!canDeploy || !page.sites.some(({ id }) => id === site)) return;
        // The checks open an incident by themselves, so there is usually one to add words to.
        const incident = incidents.find(({ site_id, ended_at }) => site_id === site && ended_at === null);
        setTask(incident ? { kind: 'note', incident } : { kind: 'open', site });
        // Read once, when the page opens.
    }, []);

    return (
        <Card as="section" aria-labelledby="incidents-title">
            <CardHeader
                id="incidents-title"
                title="Incidents"
                description={
                    incidents.length > 0 ? `${plural(incidents.length, 'incident')} in 90 days` : 'Last 90 days'
                }
                actions={
                    canDeploy &&
                    page.sites.length > 0 && (
                        <Button size="sm" variant="default" icon={Plus} onClick={() => setTask({ kind: 'open' })}>
                            Open an incident
                        </Button>
                    )
                }
            />
            {incidents.length === 0 ? (
                <p className="px-4 pt-1 pb-4 text-[12.5px] leading-relaxed text-fg-muted">
                    None. Sokmo opens one when a site fails several checks in a row, and closes it when the site answers
                    again. For trouble the checks do not see, open one by hand.
                </p>
            ) : (
                <ol className="flex flex-col divide-y divide-line-muted">
                    {incidents.map((incident) => (
                        <Incident key={incident.id} incident={incident} canDeploy={canDeploy} onTask={setTask} />
                    ))}
                </ol>
            )}
            {canDeploy && <TaskDialog task={task} page={page} onClose={() => setTask(null)} />}
        </Card>
    );
}

function Incident({
    incident,
    canDeploy,
    onTask,
}: {
    incident: SiteIncident;
    canDeploy: boolean;
    onTask: (task: Task) => void;
}) {
    const ended = incident.ended_at !== null;
    const more: MenuItem[] = incident.automatic
        ? []
        : [
              { label: 'Rename', onSelect: () => onTask({ kind: 'rename', incident }) },
              { label: 'Delete', danger: true, onSelect: () => onTask({ kind: 'delete', incident }) },
          ];
    return (
        <li aria-labelledby={`incident-${incident.id}`} className="flex flex-col gap-3 px-4 py-3.5">
            <div className="flex flex-wrap items-start gap-x-3 gap-y-2">
                <div className="flex min-w-0 flex-[1_1_220px] flex-col gap-1">
                    <h3
                        id={`incident-${incident.id}`}
                        className="text-[12.5px] font-semibold text-fg [overflow-wrap:anywhere]"
                    >
                        {incident.title}
                    </h3>
                    <p className="text-[12px] leading-normal text-fg-muted [overflow-wrap:anywhere]">
                        {incident.site} · <Time at={incident.started_at} mode="datetime" /> ·{' '}
                        {ended ? `lasted ${incident.duration}` : `${incident.duration} so far`} ·{' '}
                        {incident.automatic ? 'found by the checks' : 'opened by hand'}
                    </p>
                </div>
                <StatusChip tone={ended ? 'ok' : 'warn'}>{incidentLabel[incident.state].toLowerCase()}</StatusChip>
                {canDeploy && (
                    <div className="ml-auto flex items-center gap-1">
                        <Button size="sm" variant="default" onClick={() => onTask({ kind: 'note', incident })}>
                            Add a note
                            <span className="sr-only"> to {incident.title}</span>
                        </Button>
                        {more.length > 0 && <Menu label={`More actions for ${incident.title}`} items={more} />}
                    </div>
                )}
            </div>
            {incident.notes.length > 0 && (
                <ol className="flex flex-col gap-3 border-l-2 border-line pl-3.5">
                    {[...incident.notes].reverse().map((note) => (
                        <li key={note.id} className="flex items-start gap-2">
                            <div className="min-w-0 flex-1">
                                <p className="text-[12px] text-fg-muted">
                                    <strong className="font-medium text-fg">{incidentLabel[note.state]}</strong> ·{' '}
                                    <Time at={note.created_at} mode="datetime" /> · {note.author}
                                </p>
                                <p className="mt-0.5 text-[12.5px] leading-relaxed whitespace-pre-line text-fg-2 [overflow-wrap:anywhere]">
                                    {note.body}
                                </p>
                            </div>
                            {canDeploy && (
                                <Button
                                    size="sm"
                                    variant="invisible"
                                    onClick={() => onTask({ kind: 'edit-note', incident, note })}
                                >
                                    Edit
                                    <span className="sr-only"> the note of {incidentLabel[note.state]}</span>
                                </Button>
                            )}
                        </li>
                    ))}
                </ol>
            )}
        </li>
    );
}

function wordsFor(task: Task): { title: string; description: string; submit: string; busy: string } {
    switch (task.kind) {
        case 'open':
            return {
                title: 'Open an incident',
                description:
                    'Every status page with this site shows it. The site is marked as degraded until you resolve it.',
                submit: 'Open incident',
                busy: 'Opening…',
            };
        case 'note':
            return {
                title: 'Add a note',
                description: task.incident.title,
                submit: 'Add note',
                busy: 'Adding…',
            };
        case 'edit-note':
            return {
                title: 'Edit the note',
                description: 'Its state and time stay as they are.',
                submit: 'Save',
                busy: 'Saving…',
            };
        case 'rename':
            return { title: 'Rename the incident', description: '', submit: 'Save', busy: 'Saving…' };
        case 'delete':
            return {
                title: `Delete “${task.incident.title}”?`,
                description:
                    'It goes from every status page, with its notes. To say it is over, add a Resolved note instead.',
                submit: 'Delete incident',
                busy: 'Deleting…',
            };
    }
}

function TaskDialog({ task, page, onClose }: { task: Task | null; page: StatusPageDetail; onClose: () => void }) {
    const [busy, setBusy] = useState(false);
    // The form stays while the dialog closes, and a new one starts empty.
    const [shown, setShown] = useState<{ task: Task; key: number } | null>(null);
    if (task && task !== shown?.task) {
        setShown({ task, key: (shown?.key ?? 0) + 1 });
    }
    if (!shown) return null;
    const words = wordsFor(shown.task);
    return (
        <Dialog
            open={task !== null}
            onClose={onClose}
            locked={busy}
            title={words.title}
            description={words.description || undefined}
            className="w-[min(520px,calc(100vw-2rem))]"
        >
            <TaskForm key={shown.key} task={shown.task} page={page} onClose={onClose} onBusy={setBusy} />
        </Dialog>
    );
}

interface TaskFields {
    site: string;
    title: string;
    state: IncidentState;
    body: string;
}

function TaskForm({
    task,
    page,
    onClose,
    onBusy,
}: {
    task: Task;
    page: StatusPageDetail;
    onClose: () => void;
    onBusy: (busy: boolean) => void;
}) {
    const incident = task.kind === 'open' ? null : task.incident;
    const ended = Boolean(incident?.ended_at);
    const states = !incident
        ? STATES.slice(0, 3)
        : ended
          ? STATES.slice(3)
          : incident.automatic
            ? STATES.slice(0, 3)
            : STATES;
    const last = incident?.state === 'ongoing' ? 'investigating' : incident?.state;
    const form = useForm<TaskFields>({
        site: (task.kind === 'open' && task.site) || (page.sites[0]?.id ?? ''),
        title: task.kind === 'rename' ? task.incident.title : '',
        state: last && states.includes(last) ? last : states[0],
        body: task.kind === 'edit-note' ? task.note.body : '',
    });
    const ref = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(ref, form.errors);
    const errors = form.errors as Record<string, string | undefined>;
    const words = wordsFor(task);
    const asksTitle = task.kind === 'open' || task.kind === 'rename';
    const asksState = task.kind === 'open' || task.kind === 'note';
    const asksBody = asksState || task.kind === 'edit-note';

    function submit(event: FormEvent<HTMLFormElement>) {
        event.preventDefault();
        const problems = compact<string>({
            title: asksTitle && !form.data.title.trim() ? 'Say what is wrong in a few words.' : undefined,
            body: asksBody && !form.data.body.trim() ? 'Write a note.' : undefined,
        });
        form.clearErrors();
        if (Object.keys(problems).length > 0) {
            form.setError(problems as Record<keyof TaskFields, string>);
            focusError();
            return;
        }
        const visit = {
            preserveScroll: true,
            onStart: () => onBusy(true),
            onFinish: () => onBusy(false),
            onSuccess: onClose,
            onError: focusError,
        };
        const path = `/incidents/${incident?.id}`;
        switch (task.kind) {
            case 'open':
                return form.post(`/status-pages/${page.id}/incidents`, visit);
            case 'note':
                return form.post(`${path}/notes`, visit);
            case 'edit-note':
                return form.put(`${path}/notes/${task.note.id}`, visit);
            case 'rename':
                return form.put(path, visit);
            case 'delete':
                return form.delete(path, visit);
        }
    }

    return (
        <form ref={ref} onSubmit={submit} noValidate className="flex flex-col gap-4">
            <FormAlert messages={[errors.incident]} />
            {task.kind === 'open' && page.sites.length > 1 && (
                <Field label="Site" error={errors.site}>
                    {({ id, describedBy, invalid }) => (
                        <Select
                            id={id}
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            value={form.data.site}
                            onChange={(event) => form.setData('site', event.target.value)}
                        >
                            {page.sites.map((site) => (
                                <option key={site.id} value={site.id}>
                                    {site.name}
                                </option>
                            ))}
                        </Select>
                    )}
                </Field>
            )}
            {asksTitle && (
                <Field label="Title" error={errors.title}>
                    {({ id, describedBy, invalid }) => (
                        <TextInput
                            id={id}
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            value={form.data.title}
                            onChange={(event) => form.setData('title', event.target.value)}
                            maxLength={120}
                            placeholder="Payments are slow"
                            autoComplete="off"
                        />
                    )}
                </Field>
            )}
            {asksState && (
                <Field
                    label="State"
                    hint={
                        incident?.automatic && !ended
                            ? 'It becomes Resolved by itself when the site answers again.'
                            : ended
                              ? 'It has ended, so a new note adds to what happened.'
                              : form.data.state === 'resolved'
                                ? 'This closes the incident.'
                                : undefined
                    }
                    error={errors.state}
                >
                    {({ id, describedBy, invalid }) => (
                        <Select
                            id={id}
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            value={form.data.state}
                            onChange={(event) => form.setData('state', event.target.value as IncidentState)}
                        >
                            {states.map((state) => (
                                <option key={state} value={state}>
                                    {incidentLabel[state]}
                                </option>
                            ))}
                        </Select>
                    )}
                </Field>
            )}
            {asksBody && (
                <Field label="Note" hint="Plain text. Visitors see it, but not who wrote it." error={errors.body}>
                    {({ id, describedBy, invalid }) => (
                        <TextArea
                            id={id}
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            value={form.data.body}
                            onChange={(event) => form.setData('body', event.target.value)}
                            maxLength={2000}
                            rows={4}
                            className="font-sans! sm:text-[12.5px]!"
                        />
                    )}
                </Field>
            )}
            <ActionBar cancel={onClose} busy={form.processing} focusCancel={task.kind === 'delete'}>
                <Button
                    type="submit"
                    variant={task.kind === 'delete' ? 'destructive' : 'primary'}
                    loading={form.processing}
                    loadingText={words.busy}
                >
                    {words.submit}
                </Button>
            </ActionBar>
        </form>
    );
}
