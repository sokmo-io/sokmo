import { Link, useForm } from '@inertiajs/react';
import type { FormEvent } from 'react';

import { Button } from '@/components/Button';
import { Card, CardHeader } from '@/components/Card';
import { Field, TextInput } from '@/components/Field';
import { useRoomy } from '@/hooks/useWide';
import type { ServerShowPageProps } from '@/types/pages';

import { Summary } from './bits';

const measures = [
    ['cpu', 'CPU load'],
    ['memory', 'Memory'],
    ['disk', 'Disk'],
] as const;

export function AlertLimits({ id, limits }: { id: string; limits: NonNullable<ServerShowPageProps['metric_limits']> }) {
    const form = useForm({
        cpu: String(limits.cpu),
        memory: String(limits.memory),
        disk: String(limits.disk),
    });
    const roomy = useRoomy();
    const range = (
        <p>
            Use 10 to 100, or 0 to turn an alert off. Changing a limit closes its alert without sending a recovery
            message.
        </p>
    );
    const rules = (
        <div className="space-y-1 text-xs text-fg-muted">
            <p>CPU load per core and memory use must stay high for about 10 minutes. Disk takes about 5 minutes.</p>
            <p>Alerts clear 5 points below the limit. Disk also warns below 2 GB free and needs 3 GB free to clear.</p>
        </div>
    );
    function save(event: FormEvent) {
        event.preventDefault();
        form.put(`/servers/${id}/metric-limits`, { preserveScroll: true, onSuccess: () => form.setDefaults() });
    }
    return (
        <Card as="section" id="limits" aria-labelledby="limits-title" className="scroll-mt-24">
            <CardHeader id="limits-title" title="When Sokmo alerts you" icon="bell" />
            <form className="grid gap-3 border-t border-line p-4 pt-3 text-ui" onSubmit={save}>
                {roomy && range}
                <div className="grid min-w-0 grid-cols-3 gap-3 max-sm:gap-2">
                    {measures.map(([key, label]) => (
                        <Field key={key} label={`${label} (%)`} error={form.errors[key]} className="min-w-0">
                            {({ id, describedBy, invalid }) => (
                                <TextInput
                                    id={id}
                                    name={key}
                                    aria-describedby={describedBy}
                                    aria-invalid={invalid}
                                    className="min-w-0"
                                    type="number"
                                    inputMode="numeric"
                                    required
                                    min={0}
                                    max={100}
                                    value={form.data[key]}
                                    onChange={(event) => form.setData(key, event.target.value)}
                                />
                            )}
                        </Field>
                    ))}
                </div>
                {roomy ? (
                    rules
                ) : (
                    <details className="group -mx-4">
                        <Summary>How this works</Summary>
                        <div className="grid gap-2 px-4 pb-1 text-[12.5px] text-fg-muted">
                            {range}
                            {rules}
                        </div>
                    </details>
                )}
                <div className="flex flex-wrap items-center justify-between gap-2">
                    <Link
                        href="/notifications"
                        className="text-accent-fg hover:underline max-sm:inline-flex max-sm:items-center"
                    >
                        Notification channels
                    </Link>
                    <Button type="submit" variant="primary" disabled={!form.isDirty} loading={form.processing}>
                        Save limits
                    </Button>
                </div>
            </form>
        </Card>
    );
}
