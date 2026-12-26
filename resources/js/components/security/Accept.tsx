import { useForm } from '@inertiajs/react';
import { useRef, useState } from 'react';

import { ActionBar } from '@/components/ActionBar';
import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Dialog } from '@/components/Dialog';
import { Field, TextArea } from '@/components/Field';
import { FormAlert } from '@/components/FormAlert';
import { Picker } from '@/components/Picker';
import { Time } from '@/components/Time';
import { useFocusFirstError } from '@/hooks/useFocusFirstError';
import { useNow } from '@/hooks/useNow';
import { formatDate, initials } from '@/lib/format';
import { acceptFor, dayIn } from '@/lib/security';
import type { SecurityAccepted, SecurityThing } from '@/types/security';

type Target = { thing: SecurityThing } | { accepted: SecurityAccepted };

const before = (until: string) => dayIn(-1, new Date(until).getTime());

/** Asks for the reason and the day on which Sokmo asks again. */
export function AcceptDialog({
    server,
    target,
    open,
    onClose,
}: {
    server: string;
    target: Target;
    open: boolean;
    onClose: () => void;
}) {
    const accepted = 'accepted' in target ? target.accepted : null;
    const form = useForm({
        kind: 'thing' in target ? target.thing.kind : '',
        subjects: 'thing' in target ? target.thing.items.map((item) => item.subject) : [],
        reason: accepted?.reason ?? '',
        until: accepted ? before(accepted.until) : dayIn(90),
    });
    const ref = useRef<HTMLFormElement>(null);
    const focusError = useFocusFirstError(ref, form.errors);
    const url = `/servers/${server}/security/acceptances`;
    const title = accepted?.title ?? ('thing' in target ? target.thing.title : '');
    const days = acceptFor.map(({ days: count, label }) => {
        const value = dayIn(count);
        return { value, label, detail: `Until ${formatDate(value)}` };
    });
    const known = days.some((choice) => choice.value === form.data.until);
    const done = { preserveScroll: true, onSuccess: onClose, onError: focusError };
    const errors = form.errors as Record<string, string | undefined>;
    return (
        <Dialog
            open={open}
            onClose={onClose}
            locked={form.processing}
            title={accepted ? `Accepted: ${title}` : `Accept: ${title}`}
            description="It stays on this page as accepted, not as fine. After the last day it is a thing to look at again."
        >
            <form
                ref={ref}
                noValidate
                className="grid gap-4"
                onSubmit={(event) => {
                    event.preventDefault();
                    if (accepted) form.put(`${url}/${accepted.id}`, done);
                    else form.post(url, done);
                }}
            >
                <Field label="Why is it so on purpose?" error={errors.reason}>
                    {({ id, describedBy, invalid }) => (
                        <TextArea
                            id={id}
                            required
                            data-autofocus
                            maxLength={300}
                            rows={3}
                            aria-describedby={describedBy}
                            aria-invalid={invalid}
                            value={form.data.reason}
                            onChange={(event) => form.setData('reason', event.target.value)}
                            className="min-h-20 font-sans! sm:pointer-fine:text-[12.5px]!"
                        />
                    )}
                </Field>
                <Field label="For how long?" error={errors.until}>
                    {({ id, describedBy, invalid }) => (
                        <Picker
                            id={id}
                            label="For how long?"
                            describedBy={describedBy}
                            invalid={invalid}
                            value={form.data.until}
                            options={
                                known
                                    ? days
                                    : [
                                          {
                                              value: form.data.until,
                                              label: `Until ${formatDate(form.data.until)}`,
                                              detail: 'As it is now',
                                          },
                                          ...days,
                                      ]
                            }
                            onChange={(until) => form.setData('until', until)}
                        />
                    )}
                </Field>
                <FormAlert messages={[errors.kind, errors.subjects, errors.security]} />
                <ActionBar>
                    {accepted && (
                        <Button
                            variant="danger"
                            className="mr-auto"
                            disabled={form.processing}
                            onClick={() => form.delete(`${url}/${accepted.id}`, done)}
                        >
                            Stop accepting
                        </Button>
                    )}
                    <Button variant="default" onClick={onClose} disabled={form.processing}>
                        Cancel
                    </Button>
                    <Button type="submit" loading={form.processing}>
                        {accepted ? 'Save' : 'Accept'}
                    </Button>
                </ActionBar>
            </form>
        </Dialog>
    );
}

function AcceptedItem({ server, accepted }: { server: string; accepted: SecurityAccepted }) {
    const [open, setOpen] = useState(false);
    const now = useNow(60_000);
    const [from, to] = [new Date(accepted.at).getTime(), new Date(accepted.until).getTime()];
    const passed = Math.min(100, Math.max(0, ((now - from) / (to - from)) * 100));
    return (
        <li className="grid items-center gap-x-6 gap-y-3 px-4 pt-1.5 pb-4 not-first:border-t not-first:border-line-muted not-first:pt-4 sm:grid-cols-[minmax(0,1fr)_auto] lg:grid-cols-[minmax(0,1fr)_minmax(0,.9fr)_auto]">
            <div className="flex min-w-0 items-start gap-3">
                <span
                    aria-hidden="true"
                    className="grid size-9 shrink-0 place-items-center rounded-full border border-line-strong bg-raised font-mono text-[12px] font-medium text-fg-2"
                >
                    {initials(accepted.by)}
                </span>
                <div className="grid min-w-0 gap-0.5">
                    <p className="text-[14px] leading-5 text-pretty text-fg [overflow-wrap:anywhere]">
                        “{accepted.reason}”
                    </p>
                    <p className="text-[12px] leading-4 text-fg-muted [overflow-wrap:anywhere]">
                        {accepted.by} · {accepted.title}
                        {!accepted.there && ' · Not seen any more'}
                    </p>
                </div>
            </div>
            <div className="grid gap-[7px] text-[12px] leading-4 text-fg-muted max-lg:row-start-2 sm:max-lg:col-span-2">
                <div className="relative h-2 rounded-full bg-line" aria-hidden="true">
                    <i
                        className="absolute inset-y-0 left-0 rounded-full bg-fg-subtle"
                        style={{ width: `${passed}%` }}
                    />
                    <i
                        className="absolute -top-[3px] h-3.5 w-[3px] -translate-x-1/2 rounded-sm bg-fg"
                        style={{ left: `clamp(2px, ${passed}%, calc(100% - 2px))` }}
                    />
                </div>
                <p className="flex justify-between gap-2.5">
                    <Time at={accepted.at} mode="day" prefix="Since " />
                    <Time at={accepted.until} mode="day" prefix="Asks again on " />
                </p>
            </div>
            <Button size="sm" variant="default" onClick={() => setOpen(true)}>
                Change
            </Button>
            <AcceptDialog
                key={`${accepted.reason}${accepted.until}`}
                server={server}
                target={{ accepted }}
                open={open}
                onClose={() => setOpen(false)}
            />
        </li>
    );
}

export function AcceptedCard({ server, accepted }: { server: string; accepted: SecurityAccepted[] }) {
    return (
        <Card as="section" aria-labelledby="accepted-title">
            <CardHeader id="accepted-title" title="Accepted on purpose" icon="user" />
            <ul>
                {accepted.map((one) => (
                    <AcceptedItem key={one.id} server={server} accepted={one} />
                ))}
            </ul>
        </Card>
    );
}
